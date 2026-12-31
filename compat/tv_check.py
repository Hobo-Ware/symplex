#!/usr/bin/env python3
"""Set up Live TV on a throwaway SymPlex server against a fake HDHomeRun and check watching and recording.

The fake tuner listens on 127.0.0.1 only and broadcasts short pieces of real films as endless MPEG-TS, with a
generated XMLTV guide. The script makes its own data and library folders, starts the server on 127.0.0.1 and stops
only the processes it started. A full run takes about five minutes, half of that with --part.

usage: tv_check.py --bin server/target/debug/symplex [--films DIR] [--port N] [--work DIR] [--part watch|record] [--quick] [--big]
"""
import argparse
import http.server
import json
import pathlib
import shutil
import signal
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.sax.saxutils

CLIENT = {"Accept": "application/json", "X-Plex-Client-Identifier": "tv-check", "X-Plex-Product": "tv-check"}
CHANNELS = [("2.1", "Check News", "h264"), ("4.1", "Check Films", "mpeg2"), ("7.1", "Check More", "h264")]
TUNERS = 2
failures = []


def check(name, good, detail=""):
    print(("ok    " if good else "FAIL  ") + name + (f"  [{detail}]" if detail != "" else ""), flush=True)
    if not good:
        failures.append(name)
    return good


def run(args, timeout=120):
    return subprocess.run([str(a) for a in args], capture_output=True, timeout=timeout)


def make_clips(films, work):
    sources = sorted(p for p in pathlib.Path(films).rglob("*") if p.suffix in {".mp4", ".mkv", ".mov"})
    if len(sources) < len(CHANNELS):
        raise SystemExit(f"need {len(CHANNELS)} films in {films}")
    clips = {}
    for (number, _, codec), source in zip(CHANNELS, sources):
        clip = work / f"channel-{number}.mp4"
        if not clip.exists():
            video = (["-vf", "scale=720:480,setsar=1,setfield=tff", "-c:v", "mpeg2video", "-b:v", "4000k", "-g", "15", "-bf", "2", "-flags", "+ildct+ilme"]
                     if codec == "mpeg2" else ["-vf", "scale=1280:720,setsar=1", "-c:v", "libx264", "-preset", "veryfast", "-g", "30", "-pix_fmt", "yuv420p"])
            audio = ["-c:a", "ac3", "-b:a", "192k"] if codec == "mpeg2" else ["-c:a", "aac", "-b:a", "128k"]
            out = run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-ss", "60", "-t", "30", "-i", source, "-map", "0:v:0", "-map", "0:a:0",
                       "-r", "30000/1001", *video, *audio, "-ac", "2", "-ar", "48000", clip], 600)
            if out.returncode:
                raise SystemExit(out.stderr.decode()[-800:])
        clips[number] = clip
    return clips


class Tuner:
    """An HDHomeRun as far as a DVR can tell, and the place the guide is downloaded from."""

    def __init__(self, clips):
        self.clips, self.started, self.active, self.most, self.refused = clips, time.time(), 0, 0, 0
        self.programmes, self.lock = [], threading.Lock()
        tuner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def send(self, body, kind="application/json", code=200):
                self.send_response(code)
                self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                self.send(b"")

            def do_GET(self):
                path = urllib.parse.urlparse(self.path).path
                if path == "/discover.json":
                    self.send(json.dumps({"FriendlyName": "Fake HDHomeRun", "ModelNumber": "HDTC-2US", "DeviceID": "CHECK001",
                                          "TunerCount": TUNERS, "BaseURL": tuner.base, "LineupURL": tuner.base + "/lineup.json"}).encode())
                elif path == "/lineup.json":
                    self.send(json.dumps([{"GuideNumber": n, "GuideName": name, "URL": f"{tuner.base}/auto/v{n}", "HD": int(codec == "h264")}
                                          for n, name, codec in CHANNELS]).encode())
                elif path == "/lineup_status.json":
                    self.send(json.dumps({"ScanInProgress": 0, "ScanPossible": 1, "Source": "Antenna", "SourceList": ["Antenna", "Cable"]}).encode())
                elif path == "/guide.xml":
                    self.send(tuner.guide().encode(), "text/xml")
                elif path == "/hls/index.m3u8":
                    self.send(tuner.hls_list().encode(), "application/vnd.apple.mpegurl")
                elif path.startswith("/hls/") and path[5:].startswith("part") and path.endswith(".ts"):
                    self.send((tuner.hls / path[5:]).read_bytes(), "video/mp2t")
                elif path.startswith("/auto/v") and path[7:] in tuner.clips:
                    tuner.broadcast(self, tuner.clips[path[7:]])
                else:
                    self.send(b"", code=404)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def hls_list(self):
        """A live playlist that grows with the clock, as an IPTV provider's does."""
        parts = sorted(self.hls.glob("part*.ts"))
        self.hls_started = self.hls_started or time.time()
        shown = parts[:int((time.time() - self.hls_started) / 2) + 3]
        lines = ["#EXTM3U", "#EXT-X-VERSION:3", "#EXT-X-TARGETDURATION:2", "#EXT-X-MEDIA-SEQUENCE:0"]
        for part in shown:
            lines += ["#EXTINF:2.0,", part.name]
        return "\n".join(lines + (["#EXT-X-ENDLIST"] if len(shown) == len(parts) else [])) + "\n"

    def broadcast(self, handler, clip):
        with self.lock:
            if self.active >= TUNERS:
                self.refused += 1
                handler.send(b"", code=503)
                return
            self.active += 1
            self.most = max(self.most, self.active)
        # Timestamps follow the wall clock, as a broadcast's do, so a reconnection leaves a gap of the right size.
        feed = subprocess.Popen(["ffmpeg", "-nostdin", "-v", "error", "-re", "-stream_loop", "-1", "-i", str(clip), "-c", "copy",
                                 "-output_ts_offset", f"{time.time() - self.started:.3f}", "-f", "mpegts", "pipe:1"], stdout=subprocess.PIPE)
        try:
            handler.send_response(200)
            handler.send_header("Content-Type", "video/mpeg")
            handler.end_headers()
            while chunk := feed.stdout.read1(1 << 16):
                handler.wfile.write(chunk)
        except OSError:
            pass
        finally:
            feed.kill()
            feed.wait()
            with self.lock:
                self.active -= 1

    def guide(self):
        def stamp(t):
            return time.strftime("%Y%m%d%H%M%S +0000", time.gmtime(t))

        esc = xml.sax.saxutils.escape
        out = ['<?xml version="1.0" encoding="UTF-8"?>', "<tv>"]
        for number, name, _ in CHANNELS:
            out.append(f'<channel id="c{number}.check"><display-name>{esc(name)}</display-name><lcn>{number}</lcn></channel>')
        for p in self.programmes:
            body = f"<title>{esc(p['title'])}</title>"
            if "sub" in p:
                body += f"<sub-title>{esc(p['sub'])}</sub-title>"
            body += f"<desc>A programme made for checking.</desc><category>{p.get('category', 'Series')}</category>"
            if "number" in p:
                body += f'<episode-num system="xmltv_ns">{p["number"][0] - 1}.{p["number"][1] - 1}.</episode-num>'
            if p.get("repeat"):
                body += "<previously-shown/>"
            if p.get("category") == "Movie":
                body += "<date>2026</date>"
            out.append(f'<programme start="{stamp(p["start"])}" stop="{stamp(p["stop"])}" channel="c{p["channel"]}.check">{body}</programme>')
        out.append("</tv>")
        return "\n".join(out)


class Server:
    def __init__(self, binary, work, port):
        self.binary, self.work, self.port = binary, work, port
        self.base = f"http://127.0.0.1:{port}"
        self.log = open(work / "server.log", "ab")
        self.process = None

    def start(self):
        self.process = subprocess.Popen([str(self.binary), "--data-dir", str(self.work / "data"), "--port", str(self.port), "--bind", "127.0.0.1",
                                         "--transcode-dir", str(self.work / "transcode")], stdout=self.log, stderr=self.log)
        for _ in range(200):
            if self.process.poll() is not None:
                break
            try:
                if self.call("/identity")[0] == 200:
                    return
            except OSError:
                time.sleep(0.05)
        self.stop()
        raise SystemExit(f"SymPlex did not start, see {self.log.name}")

    def stop(self, how=signal.SIGTERM):
        if self.process and self.process.poll() is None:
            self.process.send_signal(how)
            try:
                self.process.wait(15)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()

    def call(self, path, method="GET", params=None, headers=None):
        url = self.base + urllib.parse.quote(path, safe="/:%.-_~")
        if params:
            url += "?" + (params if isinstance(params, str) else urllib.parse.urlencode(params))
        request = urllib.request.Request(url, method=method, headers={**CLIENT, **(headers or {})})
        try:
            with urllib.request.urlopen(request, timeout=90) as reply:
                status, body, kind = reply.status, reply.read(), reply.headers.get("Content-Type", "")
        except urllib.error.HTTPError as error:
            status, body, kind = error.code, error.read(), error.headers.get("Content-Type", "")
        if "json" in kind:
            return status, json.loads(body)["MediaContainer"]
        return status, body


def wait_for(what, seconds, step=0.5):
    end = time.time() + seconds
    while time.time() < end:
        found = what()
        if found:
            return found
        time.sleep(step)
    return what()


def playlist_lines(body):
    return [line for line in body.decode().splitlines() if line and not line.startswith("#")]


def collect(server, base, seconds):
    """Follows a live playlist like a player and returns the segments it saw, oldest first."""
    seen, end = {}, time.time() + seconds
    while time.time() < end:
        status, body = server.call(base + "/index.m3u8")
        if status != 200:
            return seen
        for name in playlist_lines(body):
            if name not in seen:
                seen[name] = server.call(f"{base}/{name.split('?')[0]}")[1]
        time.sleep(1)
    return seen


def packets(path, stream):
    out = run(["ffprobe", "-v", "error", "-select_streams", stream, "-show_entries", "packet=pts_time", "-of", "csv=p=0", path])
    return sorted(float(x.split(",")[0]) for x in out.stdout.decode().split() if x.split(",")[0] not in ("", "N/A"))


def largest_step(times):
    return max((b - a for a, b in zip(times, times[1:])), default=99.0)


def duration(path):
    out = run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path])
    return float(out.stdout.decode().strip() or 0)


def decodes(path):
    out = run(["ffmpeg", "-nostdin", "-v", "error", "-i", path, "-f", "null", "-"], 300)
    return out.returncode == 0, out.stderr.decode()[:300]


def codecs(path):
    out = run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", path])
    return sorted(set(out.stdout.decode().split()))


def check_setup(server, tuner):
    status, body = server.call("/media/grabbers/devices")
    check("no tuner gives an empty list", status == 200 and body == {"size": 0}, body)
    check("DVR list empty", server.call("/livetv/dvrs")[1] == {"size": 0})
    check("adding without an address is refused", server.call("/media/grabbers/devices", "POST")[0] == 400)
    check("an address with no tuner gives 404", server.call("/media/grabbers/devices", "POST", {"uri": "http://127.0.0.1:1"})[0] == 404)
    check("a file that is no playlist gives 404", server.call("/media/grabbers/devices", "POST", {"uri": "/etc/hosts"})[0] == 404)
    status, body = server.call("/media/grabbers/devices", "POST", {"uri": tuner.base})
    device = body["Device"][0] if status == 200 else {}
    check("HDHomeRun added by address", device.get("tuners") == "2" and device.get("uuid") == "device://tv.plex.grabbers.hdhomerun/CHECK001", device.get("uuid"))
    again = server.call("/media/grabbers/devices", "POST", {"uri": tuner.base})[1]
    check("adding it again keeps one device", again["Device"][0]["key"] == device["key"] and server.call("/media/grabbers/devices")[1]["size"] == 1)
    channels = server.call(f"/media/grabbers/devices/{device['key']}/channels")[1]
    check("device channels listed", [c["identifier"] for c in channels["DeviceChannel"]] == [c[0] for c in CHANNELS])
    check("scan is accepted", server.call(f"/media/grabbers/devices/{device['key']}/scan", "POST", {"source": "Antenna"})[1].get("status") == 0)
    lineup = "lineup://tv.plex.providers.epg.xmltv/" + urllib.parse.quote(tuner.base + "/guide.xml", safe="") + "#Check Guide"
    body = server.call("/livetv/dvrs", "POST", {"lineup": lineup, "device": "device://nope"})[1]
    check("unknown device is named in the answer, as Plex does", body.get("message") == "The device does not exist" and body.get("status") == -1, body)
    status, body = server.call("/livetv/dvrs", "POST", {"lineup": lineup, "device": device["uuid"], "language": "eng"})
    dvr = body["Dvr"][0] if status == 200 else {}
    mapped = {m["deviceIdentifier"]: m["channelKey"] for m in dvr.get("Device", [{}])[0].get("ChannelMapping", [])}
    check("DVR created and channels matched to the guide", mapped == {n: f"c{n}.check" for n, _, _ in CHANNELS}, mapped)
    check("DVR listed by number", server.call(f"/livetv/dvrs/{dvr['key']}")[0] == 200 and server.call("/livetv/dvrs/999")[0] == 404)
    mapping = server.call("/livetv/epg/channelmap", params={"device": device["uuid"], "lineup": lineup})[1]
    check("channel map computed for a device and guide", mapping.get("size") == len(CHANNELS), mapping.get("size"))
    check("guide channels listed for a lineup", server.call("/livetv/epg/channels", params={"lineup": lineup})[1].get("size") == len(CHANNELS))
    check("channel map without arguments is refused", server.call("/livetv/epg/channelmap")[0] == 400)
    providers = server.call("/media/providers")[1]["MediaProvider"]
    check("guide provider listed", any(p["identifier"].startswith("tv.plex.providers.epg.xmltv:") for p in providers))
    return device, dvr


def check_guide(server, dvr):
    provider = f"/tv.plex.providers.epg.xmltv:{dvr['key']}"
    channels = server.call(f"{provider}/lineups/dvr/channels")[1]
    check("provider channels carry numbers and keys", [c["vcn"] for c in channels["Channel"]] == [c[0] for c in CHANNELS])
    grid = server.call(f"{provider}/grid", params={"channelGridKey": "c2.1.check"})[1]
    first = grid.get("Metadata", [{}])[0]
    check("grid lists the channel's programmes", first.get("grandparentTitle") == "Always On" and first["Media"][0]["channelVcn"] == "2.1", first.get("title"))
    now = server.call(f"{provider}/watchnow/all")[1]
    check("what is on now lists every channel", now.get("size") == len(CHANNELS), now.get("size"))
    check("one programme by its key", server.call(f"{provider}/metadata/{first['ratingKey']}")[0] == 200)


def tune(server, dvr, channel, client):
    return server.call(f"/livetv/dvrs/{dvr['key']}/channels/{channel}/tune", "POST", headers={"X-Plex-Client-Identifier": client})


def part_of(body):
    return body["Metadata"][0]["Media"][0]["Part"][0]["key"].rsplit("/", 1)[0]


def check_watching(server, tuner, dvr, work):
    started = time.time()
    status, body = tune(server, dvr, "c2.1.check", "tv-one")
    if not check("tune a channel", status == 200, body if status != 200 else f"ready in {time.time() - started:.1f}s"):
        return
    one, session = part_of(body), body["Metadata"][0]["Media"][0]["uuid"]
    seen = collect(server, one, 34)
    watched = work / "watched.ts"
    watched.write_bytes(b"".join(seen[name] for name in sorted(seen)))
    video, audio = packets(watched, "v:0"), packets(watched, "a:0")
    check("a watched channel plays without gaps", largest_step(video) < 0.1 and largest_step(audio) < 0.1,
          f"{len(seen)} segments, {video[-1] - video[0]:.1f}s, largest step video {largest_step(video):.3f}s audio {largest_step(audio):.3f}s")
    good, errors = decodes(watched)
    check("what was watched decodes without errors", good and not errors, errors)
    listed = playlist_lines(server.call(one + "/index.m3u8")[1])
    check("time shift: the first segment is still in the playlist", listed[0] == sorted(seen)[0] and len(listed) >= 14, f"{len(listed)} segments kept")

    status, body = tune(server, dvr, "c2.1.check", "tv-two")
    check("a second viewer shares the session and the tuner", status == 200 and body["Metadata"][0]["Media"][0]["uuid"] == session and tuner.active == 1, tuner.active)
    status, body = tune(server, dvr, "4.1", "tv-three")
    check("another channel takes the second tuner (MPEG-2 is converted)", status == 200 and tuner.active == 2, tuner.active)
    if status == 200:
        seen = collect(server, part_of(body), 8)
        converted = work / "converted.ts"
        converted.write_bytes(b"".join(seen[name] for name in sorted(seen)))
        check("converted channel is H.264 and AAC", codecs(converted) == ["aac", "h264"], codecs(converted))
    status, body = tune(server, dvr, "c7.1.check", "tv-four")
    check("all tuners busy gives a clear 500", status == 500 and "busy" in body.get("message", ""), body.get("message") if status == 500 else status)
    check("the tuner was never asked for more than it has", tuner.most <= TUNERS and tuner.refused == 0, tuner.most)
    sessions = server.call("/livetv/sessions")[1]
    check("sessions are listed", sessions.get("size") == 2, sessions.get("size"))
    check("one session by id", server.call(f"/livetv/sessions/{session}")[0] == 200 and server.call("/livetv/sessions/nope")[0] == 404)
    check("a stranger's viewer name gets no stream", server.call(f"/livetv/sessions/{session}/nobody/index.m3u8")[0] == 404)
    check("only segment files are served", server.call(f"{one}/ffmpeg.pid")[0] == 404 and server.call(f"{one}/..%2Fserver.pid")[0] == 404)

    query = {"path": f"/livetv/sessions/{session}", "protocol": "hls", "session": "universal-1"}
    decision = server.call("/video/:/transcode/universal/decision", params=query, headers={"X-Plex-Client-Identifier": "tv-one"})[1]
    check("universal decision for a live session", decision.get("transcodeDecisionCode") == 1001, decision.get("transcodeDecisionCode"))
    status, master = server.call("/video/:/transcode/universal/start.m3u8", params=query, headers={"X-Plex-Client-Identifier": "tv-one"})
    lines = playlist_lines(master) if status == 200 else []
    status = server.call("/video/:/transcode/universal/" + lines[0])[0] if lines else 0
    check("universal start plays the same buffer", status == 200, lines[:1])

    reports = [server.call("/:/timeline", params={"key": f"/livetv/sessions/{session}", "ratingKey": session, "state": state, "time": 1000},
                           headers={"X-Plex-Client-Identifier": "tv-three"})[0] for state in ("playing", "paused")]
    check("playback reports about a live session are accepted", reports == [200, 200], reports)
    server.call("/:/timeline", params={"key": f"/livetv/sessions/{session}", "state": "stopped"}, headers={"X-Plex-Client-Identifier": "tv-three"})
    for client in ("tv-one", "tv-two"):
        server.call("/:/timeline", params={"key": f"/livetv/sessions/{session}", "state": "stopped"}, headers={"X-Plex-Client-Identifier": client})
    status, body = tune(server, dvr, "c7.1.check", "tv-three")
    check("changing channel frees the old tuner at once", status == 200, status)
    server.call("/video/:/transcode/universal/stop", params={"session": "universal-1"}, headers={"X-Plex-Client-Identifier": "tv-one"})
    server.call("/:/timeline", params={"key": part_of(body).rsplit('/', 1)[0], "state": "stopped"}, headers={"X-Plex-Client-Identifier": "tv-three"})
    check("tuners are released when the viewers stop", wait_for(lambda: tuner.active == 0, 8), tuner.active)


def check_idle(server, tuner, dvr):
    tune(server, dvr, "c2.1.check", "tv-silent")
    started = time.time()
    check("a viewer that goes silent loses the tuner", wait_for(lambda: tuner.active == 0, 60, 2), f"released after {time.time() - started:.0f}s")


def reload_guide(server, dvr, expect):
    """Waits until the grid holds a programme of the new guide."""
    check("guide reload accepted", server.call(f"/livetv/dvrs/{dvr['key']}/reloadGuide", "POST")[0] == 200)
    provider = f"/tv.plex.providers.epg.xmltv:{dvr['key']}"

    def found():
        grid = server.call(f"{provider}/grid", params={"beginsAt<": int(time.time()) + 86400, "endsAt>": int(time.time())})[1]
        return next((m for m in grid.get("Metadata", []) if expect in (m.get("title"), m.get("grandparentTitle"))), None)

    return wait_for(found, 20)


def subscribe(server, programme, kind, **prefs):
    """Records a programme the way an app does: ask for the template, then post its parameters back."""
    status, body = server.call("/media/subscriptions/template", params={"guid": programme["guid"]})
    offers = body["SubscriptionTemplate"][0]["MediaSubscription"] if status == 200 and body.get("size") else []
    offer = next((o for o in offers if o["type"] == kind), None)
    if offer is None:
        return status, body
    extra = {"type": kind, "targetLibrarySectionID": offer["targetLibrarySectionID"], "targetSectionLocationID": offer["targetSectionLocationID"],
             **{f"prefs[{k}]": v for k, v in prefs.items()}}
    return server.call("/media/subscriptions", "POST", offer["parameters"] + "&" + urllib.parse.urlencode(extra))


def operations(server):
    return server.call("/media/subscriptions/scheduled")[1].get("MediaGrabOperation", [])


def section_items(server, section, kind):
    return server.call(f"/library/sections/{section}/all", params={"type": kind})[1].get("Metadata", [])


def check_recording(server, tuner, dvr, sections, work):
    start = int(time.time()) + 20
    tuner.programmes += [
        {"channel": "2.1", "title": "Check Show", "sub": "The First One", "number": (1, 1), "start": start, "stop": start + 30},
        {"channel": "2.1", "title": "Check Show", "sub": "The Second One", "number": (1, 2), "start": start + 3600, "stop": start + 3630},
        {"channel": "2.1", "title": "Check Show", "sub": "An Old One", "number": (1, 3), "start": start + 7200, "stop": start + 7230, "repeat": True},
    ]
    episode = reload_guide(server, dvr, "The First One")
    if not check("new guide read", episode):
        return
    status, body = subscribe(server, episode, 4, startOffsetSeconds=4, endOffsetSeconds=6)
    rule = body["MediaSubscription"][0] if status == 200 else {}
    check("subscribe to one episode from its template", status == 200 and rule.get("type") == 4, status)
    check("the same rule twice is a conflict", subscribe(server, episode, 4)[0] == 409)
    planned = [o for o in operations(server) if o["status"] == "scheduled"]
    check("the showing is scheduled", len(planned) == 1 and planned[0]["Metadata"]["title"] == "The First One", [o["status"] for o in operations(server)])
    running = wait_for(lambda: [o for o in operations(server) if o["status"] == "inprogress"], 30)
    check("the recording starts with its padding", running and abs(time.time() - (start - 4)) < 6, f"{time.time() - start + 4:.1f}s after it was due")
    activities = server.call("/activities")[1].get("Activity", [])
    check("the recording shows as an activity", any(a["type"] == "grabber.grab" for a in activities))
    episodes = wait_for(lambda: section_items(server, sections["show"], 4), 75, 2)
    if not check("the recording appears in the library", episodes):
        print(operations(server))
        return
    item = episodes[0]
    part = item["Media"][0]["Part"][0]
    path = pathlib.Path(part["file"])
    check("named so the scanner finds it", (item["grandparentTitle"], item["parentIndex"], item["index"]) == ("Check Show", 1, 1) and
          path.relative_to(work / "media/TV").as_posix() == "Check Show/Season 01/Check Show - S01E01 - The First One.ts", path.name)
    length = duration(path)
    check("the recording has the programme plus its padding", 36 <= length <= 43, f"{length:.1f}s of 40s")
    good, errors = decodes(path)
    # A live stream is cut wherever the clock says, so the last pictures may miss their neighbours.
    times = packets(path, "v:0")
    step = largest_step([t for t in times if t < times[-1] - 0.5])
    check("the recording plays from start to end", good and step < 0.1, errors or f"largest step {step:.3f}s")
    check("recorded as broadcast, not converted", codecs(path) == ["aac", "h264"], codecs(path))
    request = urllib.request.Request(server.base + part["key"], headers={**CLIENT, "Range": "bytes=0-1879"})
    with urllib.request.urlopen(request, timeout=30) as reply:
        data = reply.read()
        check("the library serves the recording", reply.status == 206 and len(data) == 1880 and data[0] == 0x47, reply.status)
    check("the working folder is gone", not (work / "media/TV/.grab").exists())
    check("the finished one-off rule is gone", server.call(f"/media/subscriptions/{rule['key']}")[0] == 404)
    check("tuner free again", wait_for(lambda: tuner.active == 0, 8), tuner.active)


def check_restart(server, tuner, dvr, sections, work):
    start = int(time.time()) + 6
    tuner.programmes.append({"channel": "4.1", "title": "Check Film", "category": "Movie", "start": start, "stop": start + 60})
    film = reload_guide(server, dvr, "Check Film")
    if not check("film in the guide", film):
        return
    status, body = subscribe(server, film, 1)
    check("subscribe to a film", status == 200, status)
    time.sleep(max(start + 20 - time.time(), 0))
    working = list((work / "media/Movies/.grab").rglob("*.ts"))
    before = working[0].stat().st_size if working else 0
    check("recording in progress before the kill", before > 100_000, before)
    server.stop(signal.SIGKILL)
    time.sleep(5)
    server.start()
    resumed = wait_for(lambda: [o for o in operations(server) if o["status"] == "inprogress"], 15)
    check("the recording is picked up after a restart", resumed)
    check("and grows again", wait_for(lambda: working and working[0].stat().st_size > before + 200_000, 15), working[0].stat().st_size if working else 0)
    films = wait_for(lambda: section_items(server, sections["movie"], 1), max(start + 60 - time.time(), 0) + 20, 2)
    if not check("the film reaches the library", films):
        return
    path = pathlib.Path(films[0]["Media"][0]["Part"][0]["file"])
    check("marked as partial", path.name == "Check Film (2026) [partial].ts" and films[0]["title"].startswith("Check Film"), path.name)
    times = packets(path, "v:0")
    span, gap = times[-1] - times[0], largest_step(times)
    check("it covers the programme apart from the restart", 54 <= span <= 63 and 3 <= gap <= 15, f"span {span:.1f}s of 60s, gap {gap:.1f}s")
    good, errors = decodes(path)
    check("the resumed recording decodes", good, errors)
    old = server.call("/media/subscriptions", params={"includeGrabs": 1})[1]
    check("a partial film keeps its rule", any(r["type"] == 1 for r in old.get("MediaSubscription", [])))


def check_rules(server, tuner, dvr):
    for rule in server.call("/media/subscriptions")[1].get("MediaSubscription", []):
        check("delete a rule", server.call(f"/media/subscriptions/{rule['key']}", "DELETE")[0] == 200)
    start = int(time.time()) + 3000
    tuner.programmes += [{"channel": n, "title": f"Clash {n}", "category": "Movie", "start": start, "stop": start + 600} for n, _, _ in CHANNELS]
    reload_guide(server, dvr, "Clash 7.1")
    provider = f"/tv.plex.providers.epg.xmltv:{dvr['key']}"
    grid = server.call(f"{provider}/grid", params={"beginsAt<": start + 1, "endsAt>": start + 1, "type": 1})[1]["Metadata"]
    wanted = {m["title"]: m for m in grid}
    rules = {title: subscribe(server, wanted[title], 1)[1]["MediaSubscription"][0]["key"] for title in ("Clash 2.1", "Clash 4.1", "Clash 7.1")}
    state = {o["Metadata"]["title"]: o["status"] for o in operations(server)}
    check("three films, two tuners: the last rule waits", state == {"Clash 2.1": "scheduled", "Clash 4.1": "scheduled", "Clash 7.1": "inactive"}, state)
    check("move a rule to the front", server.call(f"/media/subscriptions/{rules['Clash 7.1']}/move", "PUT")[0] == 200)
    state = {o["Metadata"]["title"]: o["status"] for o in operations(server)}
    check("priority decides the clash", state["Clash 7.1"] == "scheduled" and state["Clash 4.1"] == "inactive", state)
    victim = next(o for o in operations(server) if o["Metadata"]["title"] == "Clash 7.1")
    check("cancel a coming recording", server.call(victim["key"], "DELETE")[0] == 200)
    titles = {o["Metadata"]["title"]: o["status"] for o in operations(server)}
    check("the cancelled showing is gone and another takes its tuner", "Clash 7.1" not in titles and titles["Clash 4.1"] == "scheduled", titles)

    episode = reload_guide(server, dvr, "The Second One")
    status, body = subscribe(server, episode, 2, onlyNewAirings=1)
    coming = [o["Metadata"]["title"] for o in operations(server) if o["Metadata"].get("grandparentTitle") == "Check Show"]
    check("a show rule with new airings only skips repeats and what the library has", coming == ["The Second One"], coming)
    show = body["MediaSubscription"][0]["key"]
    check("edit a rule's preferences", server.call(f"/media/subscriptions/{show}", "PUT", {"prefs[onlyNewAirings]": 0})[0] == 200)
    coming = [o["Metadata"]["title"] for o in operations(server) if o["Metadata"].get("grandparentTitle") == "Check Show"]
    check("repeats are recorded once they are allowed", coming == ["The Second One", "An Old One"], coming)
    listed = server.call("/media/subscriptions", params={"includeGrabs": 1, "includeStorage": 1})[1]
    check("rules listed with their recordings", listed["size"] == 4 and all("Setting" in r for r in listed["MediaSubscription"]), listed["size"])
    check("process runs", server.call("/media/subscriptions/process", "POST")[0] == 200)
    check("unknown rule is 404", all(server.call("/media/subscriptions/999", m)[0] == 404 for m in ("GET", "PUT", "DELETE")))
    check("a rule without a type is refused", server.call("/media/subscriptions", "POST", {"hints[title]": "x"})[0] == 400)
    check("unknown operation is 404", server.call("/media/grabbers/operations/nope", "DELETE")[0] == 404)


def make_hls(clip, folder):
    folder.mkdir(parents=True, exist_ok=True)
    out = run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", clip, "-c", "copy", "-f", "hls", "-hls_time", "2", "-hls_list_size", "0",
               "-hls_segment_filename", folder / "part%03d.ts", folder / "own.m3u8"])
    if out.returncode:
        raise SystemExit(out.stderr.decode()[-600:])
    return folder


def check_playlist_and_removal(server, tuner, device, dvr, work):
    tuner.hls, tuner.hls_started = make_hls(tuner.clips["2.1"], work / "hls"), None
    playlist = work / "list.m3u"
    playlist.write_text(f'#EXTM3U\n#EXTINF:-1 tvg-id="c2.1.check" tvg-chno="9",Playlist News\n{tuner.base}/auto/v2.1\n'
                        f'#EXTINF:-1 tvg-chno="8",Playlist HLS\n{tuner.base}/hls/index.m3u8\n'
                        "#EXTINF:-1,Local file\nfile:///etc/passwd\n")
    status, body = server.call("/media/grabbers/devices", "POST", {"uri": str(playlist)})
    added = body["Device"][0] if status == 200 else {}
    listed = server.call(f"/media/grabbers/devices/{added.get('key')}/channels")[1].get("DeviceChannel", [])
    check("an M3U playlist is a tuner too, without its local files", [c["identifier"] for c in listed] == ["9", "8"], listed)
    check("join it to the DVR", server.call(f"/livetv/dvrs/{dvr['key']}/devices/{added['key']}", "PUT")[0] == 200)
    status, body = tune(server, dvr, "8", "tv-hls")
    if check("tune an HLS channel of the playlist", status == 200, body if status != 200 else ""):
        seen = collect(server, part_of(body), 8)
        watched = work / "hls-watched.ts"
        watched.write_bytes(b"".join(seen[name] for name in sorted(seen)))
        good, errors = decodes(watched)
        check("it plays", good and codecs(watched) == ["aac", "h264"] and duration(watched) >= 4, errors or f"{duration(watched):.1f}s")
        server.call("/:/timeline", params={"key": body["Metadata"][0]["key"], "state": "stopped"}, headers={"X-Plex-Client-Identifier": "tv-hls"})
    check("remove it from the DVR and delete it", server.call(f"/livetv/dvrs/{dvr['key']}/devices/{added['key']}", "DELETE")[0] == 200 and
          server.call(f"/media/grabbers/devices/{added['key']}", "DELETE")[0] == 200)
    check("delete the DVR", server.call(f"/livetv/dvrs/{dvr['key']}", "DELETE")[0] == 200 and server.call("/livetv/dvrs")[1] == {"size": 0})
    server.stop()
    server.start()
    kept = server.call("/media/grabbers/devices")[1]
    check("the setup survives a restart", kept.get("size") == 1 and kept["Device"][0]["key"] == device["key"])


def resident(process):
    return int(run(["ps", "-o", "rss=", "-p", process.pid]).stdout or 0) / 1024


def measure(server, work, channels=200, days=14):
    """Load time, memory and answer times with a guide the size of a large cable line-up."""
    start = int(time.time()) // 1800 * 1800
    guide, playlist = work / "big.xml", work / "big.m3u"
    with open(guide, "w") as out:
        out.write('<?xml version="1.0" encoding="UTF-8"?>\n<tv>\n')
        for c in range(channels):
            out.write(f'<channel id="b{c}"><display-name>Channel {c}</display-name><lcn>{c + 1}</lcn></channel>\n')
        stamp = [time.strftime("%Y%m%d%H%M%S +0000", time.gmtime(start + n * 1800)) for n in range(days * 48 + 1)]
        for c in range(channels):
            for n in range(days * 48):
                out.write(f'<programme start="{stamp[n]}" stop="{stamp[n + 1]}" channel="b{c}"><title>Show {(c * 7 + n) % 900}</title>'
                          f'<sub-title>Part {n}</sub-title><desc>{"A programme made for measuring. " * 6}</desc><category>Series</category>'
                          f'<episode-num system="xmltv_ns">{n // 48}.{n % 48}.</episode-num></programme>\n')
        out.write("</tv>\n")
    playlist.write_text("#EXTM3U\n" + "".join(f'#EXTINF:-1 tvg-id="b{c}",Channel {c}\nhttp://127.0.0.1:9/{c}\n' for c in range(channels)))
    print(f"guide: {channels} channels, {days} days, {channels * days * 48} programmes, {guide.stat().st_size / 1e6:.0f} MB of XMLTV")
    before = resident(server.process)
    device = server.call("/media/grabbers/devices", "POST", {"uri": str(playlist)})[1]["Device"][0]
    lineup = "lineup://tv.plex.providers.epg.xmltv/" + urllib.parse.quote(str(guide), safe="") + "#Big"
    began, most = time.time(), before
    creation = threading.Thread(target=lambda: server.call("/livetv/dvrs", "POST", {"lineup": lineup, "device": device["uuid"]}))
    creation.start()

    def loaded():
        nonlocal most
        most = max(most, resident(server.process))
        return not any(a["type"] == "provider.epg.load" for a in server.call("/activities")[1].get("Activity", [])) and not creation.is_alive()

    time.sleep(0.5)
    wait_for(loaded, 300, 0.2)
    creation.join()
    dvr = server.call("/livetv/dvrs")[1]["Dvr"][0]
    print(f"loaded in {time.time() - began:.1f}s; memory {before:.0f} MB before, {most:.0f} MB at most, {resident(server.process):.0f} MB after")
    provider = f"/tv.plex.providers.epg.xmltv:{dvr['key']}"
    now = int(time.time())
    first = server.call(f"{provider}/grid", params={"channelGridKey": "b0"})[1]["Metadata"][0]
    requests = {
        "DVR list": ("/livetv/dvrs", None),
        "providers": ("/media/providers", None),
        "guide channels": (f"{provider}/lineups/dvr/channels", None),
        "grid, one channel, one day": (f"{provider}/grid", {"channelGridKey": "b5"}),
        "grid, 2 hours, all channels": (f"{provider}/grid", {"beginsAt<": now + 7200, "endsAt>": now}),
        "what is on": (f"{provider}/watchnow/all", None),
        "shows, first page": (f"{provider}/sections/2/all", {"X-Plex-Container-Start": 0, "X-Plex-Container-Size": 50}),
        "template": ("/media/subscriptions/template", {"guid": first["guid"]}),
        "record a whole show": None,
        "scheduled": ("/media/subscriptions/scheduled", None),
        "tune (no signal)": None,
    }
    for name, request in requests.items():
        if name == "record a whole show":
            began = time.time()
            status = subscribe(server, first, 2)[0]
            print(f"{name}: {(time.time() - began) * 1000:.0f} ms, status {status}")
            continue
        if request is None:
            continue
        times = []
        for _ in range(5):
            began = time.time()
            status, body = server.call(request[0], params=request[1])
            times.append((time.time() - began) * 1000)
        print(f"{name}: first {times[0]:.0f} ms, then {sorted(times[1:])[1]:.0f} ms, status {status}, {body.get('size')} items")
    print(f"memory after the requests {resident(server.process):.0f} MB; guide database "
          f"{sum(f.stat().st_size for f in (work / 'data').rglob('symplex-epg.db*')) / 1e6:.0f} MB")


def main():
    options = argparse.ArgumentParser()
    options.add_argument("--bin", required=True)
    options.add_argument("--films", default=str(pathlib.Path.home() / "Documents/symplex/dl"))
    options.add_argument("--port", type=int, default=32515)
    options.add_argument("--work")
    options.add_argument("--big", action="store_true", help="only measure a guide of 200 channels and 14 days")
    options.add_argument("--part", choices=["watch", "record"], help="run only the watching or only the recording checks")
    options.add_argument("--quick", action="store_true", help="skip the 45 second wait for an idle viewer")
    args = options.parse_args()
    work = pathlib.Path(args.work or tempfile.mkdtemp(prefix="symplex-tv-check-")).resolve()
    for name in ("data", "media", "transcode"):
        shutil.rmtree(work / name, ignore_errors=True)
    for name in ("data", "media/Movies", "media/TV", "clips"):
        (work / name).mkdir(parents=True, exist_ok=True)
    server = Server(pathlib.Path(args.bin).resolve(), work, args.port)
    if args.big:
        server.start()
        try:
            server.call("/library/sections/all", "POST", {"name": "TV", "type": "show", "agent": "tv.plex.agents.none", "location": str(work / "media/TV")})
            measure(server, work)
        finally:
            server.stop()
        return
    tuner = Tuner(make_clips(args.films, work / "clips"))
    now = int(time.time())
    tuner.programmes = [{"channel": n, "title": "Always On", "sub": f"Hour on {n}", "start": now - 600, "stop": now + 3000} for n, _, _ in CHANNELS]
    server.start()
    try:
        sections = {}
        for kind, name, folder in (("movie", "Movies", "Movies"), ("show", "TV", "TV")):
            status, body = server.call("/library/sections/all", "POST", {"name": name, "type": kind, "agent": "tv.plex.agents.none",
                                                                        "language": "en-US", "location": str(work / "media" / folder)})
            listed = server.call("/library/sections")[1]["Directory"]
            sections[kind] = next(int(d["key"]) for d in listed if d["title"] == name)
        check("without a DVR, recording rules are refused as Plex refuses them", server.call("/media/subscriptions")[0] == 401)
        device, dvr = check_setup(server, tuner)
        if args.part != "record":
            check_guide(server, dvr)
            check_watching(server, tuner, dvr, work)
            if not args.quick:
                check_idle(server, tuner, dvr)
        if args.part != "watch":
            check_recording(server, tuner, dvr, sections, work)
            check_restart(server, tuner, dvr, sections, work)
            check_rules(server, tuner, dvr)
            check_playlist_and_removal(server, tuner, device, dvr, work)
    finally:
        server.stop()
    print(f"\n{len(failures)} failed" + (f": {failures}" if failures else ""))
    raise SystemExit(1 if failures else 0)


if __name__ == "__main__":
    main()
