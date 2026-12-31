#!/usr/bin/env python3
"""Play every film through every delivery path on a throwaway SymPlex server and check what comes out.

The script makes its own data folder, lists the films in its database (no scanner needed), starts the server,
and then for each path checks that segments join with continuous timestamps, also after seeking, that they
decode, and how long the first one takes. It stops only the server it started.

usage: play_check.py --bin server/target/release/symplex [--films DIR] [--port N] [--work DIR]
                     [--plex URL --plex-media DIR] [--only TEXT]
"""
import argparse
import json
import os
import pathlib
import random
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}

CLIENT = {"Accept": "application/json", "X-Plex-Client-Identifier": "play-check", "X-Plex-Product": "play-check",
          "X-Plex-Platform": "Generic", "X-Plex-Device-Name": "play-check"}
UNIVERSAL = "/video/:/transcode/universal/"
TARGET = "add-transcode-target(type=videoProfile&context=streaming&protocol={protocol}&container={container}&videoCodec={video}&audioCodec={audio}&subtitleCodec=webvtt,srt)"


def run(args, **options):
    return subprocess.run(args, capture_output=True, timeout=options.pop("timeout", 120), **options)


class Server:
    def __init__(self, base):
        self.base = base

    def request(self, path, params=None, headers=None, limit=None):
        url = self.base + path + ("?" + urllib.parse.urlencode(params) if params else "")
        request = urllib.request.Request(url, headers={**CLIENT, **(headers or {})})
        try:
            with urllib.request.urlopen(request, timeout=90) as reply:
                return reply.status, dict(reply.headers), reply.read(limit) if limit else reply.read()
        except urllib.error.HTTPError as error:
            return error.code, dict(error.headers), error.read()


def probe_streams(path):
    out = run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", str(path)])
    return json.loads(out.stdout or "{}")


def has_its_end(path, duration):
    """A download cut short still reports the full duration, so decode a frame from near the end."""
    out = run(["ffmpeg", "-nostdin", "-v", "error", "-ss", str(max(duration - 10, 0)), "-i", str(path), "-map", "0:v:0", "-frames:v", "1",
               "-vf", "scale=16:16", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
    return len(out.stdout) > 0


def films(folder):
    found = []
    for path in sorted(pathlib.Path(folder).rglob("*")):
        if path.suffix.lower() not in {".mp4", ".mkv", ".mov", ".m4v", ".webm"}:
            continue
        size = path.stat().st_size
        time.sleep(0.5)
        info = probe_streams(path)
        if path.stat().st_size != size or not info.get("format", {}).get("duration") or not has_its_end(path, float(info["format"]["duration"])):
            print(f"skipped, incomplete or unreadable file: {path.name}")
            continue
        found.append((path, info))
    return found


def make_hdr(work):
    """Ten seconds of flat HDR10 grey at the signal level of 100 nits, so the tone mapped brightness can be predicted."""
    path = work / "HDR grey (2026).mp4"
    run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "color=0x828282:s=1280x720:r=24:d=10",
         "-f", "lavfi", "-i", "sine=frequency=440:duration=10", "-c:v", "libx265", "-pix_fmt", "yuv420p10le",
         "-x265-params", "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
         "-tag:v", "hvc1", "-c:a", "aac", "-shortest", str(path)], check=True)
    return path


def make_subtitles(path, duration):
    def stamp(t):
        return f"{int(t // 3600):02}:{int(t // 60 % 60):02}:{int(t % 60):02},000"
    cues = [f"{n + 1}\n{stamp(at)} --> {stamp(at + 3)}\nSubtitle line {n + 1} at {int(at)} seconds\n"
            for n, at in enumerate(range(0, int(duration), 4))]
    path.write_text("\n".join(cues))


def fill_database(database, entries):
    now = int(time.time())
    db = sqlite3.connect(database)

    def insert(table, **values):
        names = ",".join(f'"{n}"' for n in values)
        cursor = db.execute(f"insert into {table} ({names}) values ({','.join('?' * len(values))})", list(values.values()))
        return cursor.lastrowid

    section = insert("library_sections", name="Play check", section_type=1, language="en-US", agent="tv.plex.agents.movie",
                     scanner="Plex Movie", uuid="00000000-0000-4000-8000-000000000001", created_at=now, updated_at=now)
    items = []
    for path, info, sidecar in entries:
        streams = info["streams"]
        video = next(s for s in streams if s["codec_type"] == "video" and not s.get("disposition", {}).get("attached_pic"))
        audio = next((s for s in streams if s["codec_type"] == "audio"), None)
        duration = int(float(info["format"]["duration"]) * 1000)
        size = path.stat().st_size
        bitrate = int(info["format"].get("bit_rate") or size * 8000 // duration)
        rate = video.get("avg_frame_rate", "24/1").split("/")
        fps = float(rate[0]) / float(rate[1] or 1) if float(rate[1] or 0) else 24.0
        container = {".mkv": "mkv", ".mp4": "mp4", ".mov": "mov", ".m4v": "mp4", ".webm": "webm"}[path.suffix.lower()]
        title = path.stem
        item = insert("metadata_items", library_section_id=section, metadata_type=1, guid=f"local://play-check/{len(items) + 1}",
                      title=title, title_sort=title, duration=duration, added_at=now, created_at=now, updated_at=now)
        media = insert("media_items", library_section_id=section, metadata_item_id=item, width=video["width"], height=video["height"],
                       size=size, duration=duration, bitrate=bitrate, container=container, video_codec=video["codec_name"],
                       audio_codec=audio["codec_name"] if audio else "", frames_per_second=round(fps, 3),
                       audio_channels=audio.get("channels") if audio else None)
        part = insert("media_parts", media_item_id=media, file=str(path), hash=f"{len(items) + 1:040x}", size=size, duration=duration)

        def stream(kind, codec, index, extra=None, **more):
            return insert("media_streams", stream_type_id=kind, media_item_id=media, media_part_id=part, codec=codec, index=index,
                          language="en", created_at=now, updated_at=now, extra_data=json.dumps(extra or {}), **more)

        colors = {"ma:colorTrc": video["color_transfer"]} if video.get("color_transfer") else {}
        stream(1, video["codec_name"], video["index"], {"ma:width": str(video["width"]), "ma:height": str(video["height"]),
               "ma:frameRate": f"{fps:.3f}", "ma:level": str(max(video.get("level", 40), 0)),
               "ma:bitDepth": "10" if "10" in video.get("pix_fmt", "") else "8", **colors})
        if audio:
            stream(2, audio["codec_name"], audio["index"], {"ma:samplingRate": audio.get("sample_rate", "48000")},
                   channels=audio.get("channels", 2), default=1)
        subtitle = stream(3, "srt", None, url=sidecar.resolve().as_uri())
        items.append({"id": item, "part": part, "subtitle": subtitle, "path": path, "duration": duration / 1000,
                      "fps": fps, "video": video["codec_name"], "audio": audio["codec_name"] if audio else None, "hdr": bool(colors.get("ma:colorTrc") == "smpte2084")})
    db.commit()
    db.close()
    return items


def boxes(data, start, end):
    while start + 8 <= end:
        size, kind, head = struct.unpack(">I", data[start:start + 4])[0], data[start + 4:start + 8], 8
        if size == 1:
            size, head = struct.unpack(">Q", data[start + 8:start + 16])[0], 16
        if size < head:
            return
        yield kind, start + head, start + size
        start += size


def find(data, path, start=0, end=None):
    for kind, inner, after in boxes(data, start, len(data) if end is None else end):
        if kind == path[0]:
            if len(path) == 1:
                yield inner, after
            else:
                yield from find(data, path[1:], inner, after)


def fragment_times(header, segment):
    """{track: (first presentation time, end)} of a fragmented MP4 segment, from its decode time and sample table."""
    scales, lengths, out = {}, {}, {}
    for a, b in find(header, [b"moov", b"trak"]):
        track = next(struct.unpack(">I", header[x + (20 if header[x] else 12):][:4])[0] for x, _ in find(header, [b"tkhd"], a, b))
        scales[track] = next(struct.unpack(">I", header[x + (20 if header[x] else 12):][:4])[0] for x, _ in find(header, [b"mdia", b"mdhd"], a, b))
    for a, _ in find(header, [b"moov", b"mvex", b"trex"]):
        _, track, _, length = struct.unpack(">IIII", header[a:a + 16])
        lengths[track] = length
    for a, b in find(segment, [b"moof", b"traf"]):
        at, _ = next(find(segment, [b"tfhd"], a, b))
        flags, track = struct.unpack(">II", segment[at:at + 8])
        length, at = lengths.get(track, 0), at + 8 + (8 if flags & 1 else 0) + (4 if flags & 2 else 0)
        if flags & 8:
            length = struct.unpack(">I", segment[at:at + 4])[0]
        at, _ = next(find(segment, [b"tfdt"], a, b))
        decode = struct.unpack(">Q" if segment[at] else ">I", segment[at + 4:at + (12 if segment[at] else 8)])[0]
        for at, _ in find(segment, [b"trun"], a, b):
            word, count = struct.unpack(">II", segment[at:at + 8])
            flags, version, p = word & 0xFFFFFF, word >> 24, at + 8
            p += (4 if flags & 1 else 0) + (4 if flags & 4 else 0)
            for _ in range(count):
                duration, shift = length, 0
                if flags & 0x100:
                    duration, p = struct.unpack(">I", segment[p:p + 4])[0], p + 4
                p += (4 if flags & 0x200 else 0) + (4 if flags & 0x400 else 0)
                if flags & 0x800:
                    shift, p = struct.unpack(">i" if version else ">I", segment[p:p + 4])[0], p + 4
                scale = scales[track]
                first, end = (decode + shift) / scale, (decode + shift + duration) / scale
                low, high = out.get(track, (first, end))
                out[track] = (min(low, first), max(high, end))
                decode += duration
    return {"video" if scales[t] == max(scales.values()) and len(scales) > 1 else "stream": v for t, v in out.items()}


def packet_times(path, frame):
    out = run(["ffprobe", "-v", "error", "-show_entries", "packet=codec_type,pts_time,duration_time", "-of", "compact=p=0", str(path)])
    times = {}
    for line in out.stdout.decode().split():
        fields = dict(f.split("=", 1) for f in line.split("|") if "=" in f)
        try:
            start = float(fields["pts_time"])
        except (KeyError, ValueError):
            continue
        length = fields.get("duration_time", "N/A")
        length = float(length) if length != "N/A" else frame if fields["codec_type"] == "video" else 0.0
        low, high = times.get(fields["codec_type"], (start, start + length))
        times[fields["codec_type"]] = (min(low, start), max(high, start + length))
    return times


class Rendition:
    """One playlist's worth of segments: fetching, timing and the times inside each."""

    def __init__(self, server, work, film, root, fragmented, names):
        self.server, self.work, self.film, self.root, self.fragmented, self.names = server, work, film, root, fragmented, names
        self.header = b""
        self.seen = {}

    def fetch(self, n):
        started = time.time()
        status, _, data = self.server.request(f"{self.root}/{self.names(n)}")
        took = time.time() - started
        if status != 200:
            raise AssertionError(f"segment {n} answered {status}")
        if self.fragmented and not self.header:
            status, _, self.header = self.server.request(f"{self.root}/{'header' if self.root[-2:] in ('/0', '/1') else 'header.mp4'}")
            assert status == 200, f"header answered {status}"
        return data, took

    def times(self, data):
        if self.fragmented:
            return fragment_times(self.header, data)
        path = self.work / "segment.ts"
        path.write_bytes(data)
        return packet_times(path, 1 / self.film["fps"])

    def check_joins(self, order, tolerance):
        """Fetches segments in `order`; every pair of neighbours must meet without a gap or overlap."""
        data = {}
        for n in order:
            body, _ = self.fetch(n)
            data.setdefault(n, []).append(body)
        worst = {}
        for n in sorted(data):
            if n + 1 not in data:
                continue
            before, after = self.times(data[n][-1]), self.times(data[n + 1][-1])
            for stream, (start, _) in after.items():
                gap = start - before[stream][1]
                if abs(gap) > abs(worst.get(stream, (0, 0))[0]):
                    worst[stream] = (gap, n)
        bad = {s: f"{g * 1000:.1f} after segment {n}" for s, (g, n) in worst.items() if abs(g) > tolerance}
        assert not bad, f"joins off by (ms) {bad}"
        return data, max((abs(g) for g, _ in worst.values()), default=0)

    def check_decode(self, data, first, count):
        joined = self.header + b"".join(data[n][-1] for n in range(first, first + count))
        out = run(["ffmpeg", "-nostdin", "-v", "error", "-i", "pipe:0", "-f", "null", "-"], input=joined)
        errors = [l for l in out.stderr.decode().splitlines() if l.strip()]
        assert out.returncode == 0 and len(errors) == 0, f"decode errors: {errors[:3]}"


def seek_order(count):
    """The opening, then random jumps; each landing fetches two in a row and then the one before, which forces a restart."""
    order = list(range(min(4, count)))
    for spot in random.sample(range(5, max(count - 3, 6)), min(3, max(count - 8, 0))):
        order += [spot, spot + 1, spot - 1, spot]
    return [n for n in order if n < count]


def session_params(film, name, protocol, container, video, audio, **more):
    return {"path": f"/library/metadata/{film['id']}", "session": name, "directPlay": 0, "protocol": protocol,
            "subtitles": "none", "X-Plex-Client-Profile-Extra": TARGET.format(protocol=protocol, container=container, video=video, audio=audio), **more}


def check_direct(server, work, film):
    status, _, body = server.request(f"/library/metadata/{film['id']}")
    key = json.loads(body)["MediaContainer"]["Metadata"][0]["Media"][0]["Part"][0]["key"]
    size = film["path"].stat().st_size
    started = time.time()
    status, headers, first = server.request(key, headers={"Range": "bytes=0-65535"})
    took = time.time() - started
    assert status == 206 and headers.get("content-range") == f"bytes 0-65535/{size}", f"range answered {status}"
    with open(film["path"], "rb") as source:
        assert first == source.read(65536), "first bytes differ"
        at = random.randrange(size - 65536)
        source.seek(at)
        status, _, piece = server.request(key, headers={"Range": f"bytes={at}-{at + 65535}"})
        assert status == 206 and piece == source.read(65536), "bytes after seeking differ"
    return took, "bytes identical"


def check_hls(server, work, film, container, stream_copy, burn=False):
    name = f"check-{film['id']}-{container}-{int(stream_copy)}-{int(burn)}"
    params = session_params(film, name, "hls", container, "h264,hevc" if stream_copy else "h264", "aac,ac3" if stream_copy else "aac",
                            directStream=int(stream_copy), directStreamAudio=int(stream_copy))
    if burn:
        params.update(subtitles="burn", subtitleStreamID=film["subtitle"])
    started = time.time()
    status, _, master = server.request(UNIVERSAL + "start.m3u8", params)
    assert status == 200, f"start answered {status}"
    child = master.decode().strip().splitlines()[-1]
    root = UNIVERSAL + child.rsplit("/", 1)[0]
    status, _, index = server.request(UNIVERSAL + child)
    assert status == 200, f"index answered {status}"
    listed = [line for line in index.decode().splitlines() if line and not line.startswith("#")]
    rendition = Rendition(server, work, film, root, container == "mp4", lambda n: listed[n])
    rendition.fetch(0)
    first = time.time() - started
    data, worst = rendition.check_joins(seek_order(len(listed)), 0.003)
    rendition.check_decode(data, 0, min(4, len(listed)))
    server.request(UNIVERSAL + "stop", {"session": name})
    return first, f"{len(listed)} segments, worst join {worst * 1000:.1f} ms"


def check_dash(server, work, film, stream_copy):
    name = f"check-{film['id']}-dash-{int(stream_copy)}"
    params = session_params(film, name, "dash", "mp4", "h264,hevc" if stream_copy else "h264", "aac",
                            directStream=int(stream_copy), directStreamAudio=int(stream_copy))
    started = time.time()
    status, _, manifest = server.request(UNIVERSAL + "start.mpd", params)
    assert status == 200, f"start answered {status}"
    count = sum(1 + int(s.split('r="')[1].split('"')[0]) if 'r="' in s else 1 for s in manifest.decode().split("<SegmentTimeline>")[1].split("</SegmentTimeline>")[0].split("<S ")[1:])
    order, first, worst = seek_order(count), None, 0
    for representation in ("0", "1") if film["audio"] else ("0",):
        rendition = Rendition(server, work, film, f"{UNIVERSAL}session/{name}/{representation}", True, lambda n: f"{n}.m4s")
        rendition.fetch(0)
        first = first or time.time() - started
        data, gap = rendition.check_joins(order, 0.003)
        rendition.check_decode(data, 0, min(4, count))
        worst = max(worst, gap)
    server.request(UNIVERSAL + "stop", {"session": name})
    return first, f"{count} segments, worst join {worst * 1000:.1f} ms"


def check_progressive(server, work, film):
    name = f"check-{film['id']}-http"
    offset = int(film["duration"] / 2)
    params = session_params(film, name, "http", "mkv", "h264,hevc", "aac", offset=offset)
    started = time.time()
    status, _, data = server.request(UNIVERSAL + "start.mkv", params, limit=3_000_000)
    first = time.time() - started
    assert status == 200 and len(data) > 100_000, f"answered {status} with {len(data)} bytes"
    path = work / "progressive.mkv"
    path.write_bytes(data)
    kinds = {s["codec_type"] for s in probe_streams(path).get("streams", [])}
    assert "video" in kinds, "no video in the stream"
    return first, f"from {offset}s, {'+'.join(sorted(kinds))}"


def luma(path):
    out = run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(path), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
    return out.stdout[len(out.stdout) // 3] if out.stdout else None


def check_tone_map(server, work, film):
    name = f"check-{film['id']}-tone"
    status, _, _ = server.request(UNIVERSAL + "start.m3u8", session_params(film, name, "hls", "mpegts", "h264", "aac", directStream=0))
    assert status == 200, f"start answered {status}"
    status, _, data = server.request(f"{UNIVERSAL}session/{name}/base/00000.ts")
    path = work / "tone.ts"
    path.write_bytes(data)
    stream = next(s for s in probe_streams(path)["streams"] if s["codec_type"] == "video")
    grey = luma(path)
    server.request(UNIVERSAL + "stop", {"session": name})
    assert stream.get("color_transfer") == "bt709" and stream["pix_fmt"] == "yuv420p", f"output is {stream.get('color_transfer')} {stream['pix_fmt']}"
    expected = 16 + 219 * (100 / 203) ** (1 / 2.4)
    assert abs(grey - expected) < 10, f"100 nit grey came out as Y {grey}, expected about {expected:.0f}"
    return None, f"100 nit grey -> Y {grey} (expected about {expected:.0f}), BT.709 8-bit"


def check_burn_visible(server, work, film):
    """The same frame with and without subtitles must differ in the lower part of the picture and only there."""
    frames = []
    for burn in (False, True):
        name = f"check-{film['id']}-visible-{int(burn)}"
        params = session_params(film, name, "hls", "mpegts", "h264", "aac", directStream=0)
        if burn:
            params.update(subtitles="burn", subtitleStreamID=film["subtitle"])
        server.request(UNIVERSAL + "start.m3u8", params)
        status, _, data = server.request(f"{UNIVERSAL}session/{name}/base/00000.ts")
        assert status == 200, f"segment answered {status}"
        path = work / "burn.ts"
        path.write_bytes(data)
        out = run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(path), "-ss", "2", "-vf", "scale=64:36:flags=area,format=gray",
                   "-frames:v", "1", "-f", "rawvideo", "-"])
        frames.append(out.stdout)
        server.request(UNIVERSAL + "stop", {"session": name})
    changed = [i // 64 for i, (a, b) in enumerate(zip(*frames)) if abs(a - b) > 20]
    lower, upper = sum(row >= 24 for row in changed), sum(row < 24 for row in changed)
    assert lower > 5 and upper <= lower / 10, f"pixels changed: {lower} in the lower third, {upper} above"
    return None, f"text visible ({lower} cells changed, {upper} above the lower third)"


def plex_comparison(plex, symplex, plex_media, work):
    """Time to the first segment for the same file and the same request on both servers."""
    target = TARGET.format(protocol="hls", container="mpegts", video="h264", audio="aac")
    title = pathlib.Path(plex_media).stem
    for label, extra in (("remux", {"directStream": 1}), ("transcode", {"directStream": 0, "videoResolution": "1280x720", "maxVideoBitrate": 4000})):
        row = []
        for server, name in ((plex, "Plex"), (symplex, "SymPlex")):
            status, _, body = server.request("/hubs/search", {"query": title.split(" (")[0], "limit": 5})
            keys = [m["ratingKey"] for hub in json.loads(body)["MediaContainer"].get("Hub", []) if hub.get("type") == "movie" for m in hub.get("Metadata", [])]
            if not keys:
                row.append(f"{name}: film not found")
                continue
            session = f"play-check-{label}-{int(time.time())}"
            params = {"path": f"/library/metadata/{keys[0]}", "session": session, "directPlay": 0, "protocol": "hls", "subtitles": "none",
                      "X-Plex-Client-Profile-Extra": target, "X-Plex-Session-Identifier": session, "X-Plex-Platform": "Chrome", **extra}
            started = time.time()
            server.request(UNIVERSAL + "decision", params)
            status, _, master = server.request(UNIVERSAL + "start.m3u8", params)
            if status != 200:
                row.append(f"{name}: start answered {status}")
                continue
            child = master.decode().strip().splitlines()[-1]
            status, _, index = server.request(UNIVERSAL + child)
            listed = [l for l in index.decode().splitlines() if l and not l.startswith("#")]
            status, _, segment = server.request(UNIVERSAL + child.rsplit("/", 1)[0] + "/" + listed[0])
            first = time.time() - started
            middle = time.time()
            server.request(UNIVERSAL + child.rsplit("/", 1)[0] + "/" + listed[len(listed) * 2 // 3])
            row.append(f"{name}: first segment {first:.2f}s, after a far seek {time.time() - middle:.2f}s")
            server.request(UNIVERSAL + "stop", {"session": session})
        print(f"  {label:10} {' | '.join(row)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", required=True)
    parser.add_argument("--films", default=str(pathlib.Path.home() / "Documents/symplex/dl"))
    parser.add_argument("--port", type=int, default=32513)
    parser.add_argument("--work")
    parser.add_argument("--plex", help="a real Plex server to time the same requests against")
    parser.add_argument("--plex-media", help="a film file both servers have")
    parser.add_argument("--only", default="", help="only films whose name contains this")
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    random.seed(args.seed)

    work = pathlib.Path(args.work or tempfile.mkdtemp(prefix="play-check-")).resolve()
    data = work / "data"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    log = open(work / "server.log", "w")

    server = Server(f"http://127.0.0.1:{args.port}")
    command = [str(pathlib.Path(args.bin).resolve()), "--data-dir", str(data), "--port", str(args.port), "--bind", "127.0.0.1",
               "--transcode-dir", str(work / "transcode")]

    def start():
        process = subprocess.Popen(command, env={**os.environ, **OFFLINE}, stdout=log, stderr=log, stdin=subprocess.DEVNULL)
        for _ in range(100):
            if process.poll() is not None:
                sys.exit(f"the server did not start, see {work / 'server.log'}")
            try:
                server.request("/identity")
                return process
            except OSError:
                time.sleep(0.1)
        process.terminate()
        sys.exit("the server did not answer")

    def stop(process):
        process.terminate()
        process.wait(timeout=20)

    try:
        server.request("/identity")
        sys.exit(f"something already answers on port {args.port}")
    except OSError:
        pass

    stop(start())
    listed = [(p, i) for p, i in films(args.films) if args.only.lower() in p.name.lower()]
    hdr = make_hdr(work)
    listed.append((hdr, probe_streams(hdr)))
    plex_file = pathlib.Path(args.plex_media) if args.plex_media else None
    if plex_file:
        listed.append((plex_file.resolve(), probe_streams(plex_file)))
    entries = []
    for number, (path, info) in enumerate(listed):
        sidecar = work / f"subtitles-{number}.srt"
        make_subtitles(sidecar, float(info["format"]["duration"]))
        entries.append((path, info, sidecar))
    items = fill_database(data / "symplex.db", entries)

    process = start()
    failures = 0
    try:
        for film in items:
            if plex_file and film["path"] == plex_file.resolve():
                continue
            print(f"\n{film['path'].stem}  [{film['video']} + {film['audio']}, {film['duration']:.0f}s]")
            copies = film["video"] in ("h264", "hevc")
            checks = [("direct file", lambda: check_direct(server, work, film))]
            if copies:
                checks += [("remux HLS", lambda: check_hls(server, work, film, "mpegts", True)),
                           ("remux DASH", lambda: check_dash(server, work, film, True))]
            checks += [("HLS ts", lambda: check_hls(server, work, film, "mpegts", False)),
                       ("HLS fmp4", lambda: check_hls(server, work, film, "mp4", False)),
                       ("DASH", lambda: check_dash(server, work, film, False)),
                       ("burned subs", lambda: check_hls(server, work, film, "mpegts", False, burn=True)),
                       ("subs visible", lambda: check_burn_visible(server, work, film)),
                       ("progressive", lambda: check_progressive(server, work, film))]
            if film["hdr"]:
                checks.append(("HDR to SDR", lambda: check_tone_map(server, work, film)))
                checks = [c for c in checks if c[0] != "subs visible"]
            for label, check in checks:
                try:
                    first, note = check()
                    timing = f"first data {first:6.2f}s" if first is not None else " " * 17
                    print(f"  ok   {label:13} {timing}  {note}")
                except Exception as error:
                    failures += 1
                    print(f"  FAIL {label:13} {type(error).__name__}: {error}")
                sys.stdout.flush()
        if args.plex and plex_file:
            print(f"\nSame requests on both servers, {plex_file.stem}")
            plex_comparison(Server(args.plex), server, plex_file, work)
    finally:
        stop(process)
    left = run(["ps", "-axo", "command="]).stdout.decode()
    if str(work / "transcode") in "".join(l for l in left.splitlines(True) if l.startswith("ffmpeg") or "/ffmpeg " in l):
        failures += 1
        print("FAIL an ffmpeg process outlived the server")
    print(f"\n{failures} failures; server log at {work / 'server.log'}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
