"""Makes the damaged, odd and hostile media that torture_check.py throws at the server.

Everything is generated with ffmpeg from test signals and then damaged with a fixed seed, so a failure repeats.
"""
import os
import pathlib
import random
import shutil
import struct
import subprocess
import zlib

SEED = 20260101
# PTS wraps at 2^33 ticks of a 90 kHz clock; starting this far below puts the wrap inside a short clip.
WRAP_SECONDS = 2**33 / 90000 - 6


def ffmpeg(*args, out=None):
    command = ["ffmpeg", "-nostdin", "-v", "error", "-y", *map(str, args)] + ([str(out)] if out else [])
    done = subprocess.run(command, capture_output=True, timeout=120)
    if done.returncode:
        raise RuntimeError(f"ffmpeg {' '.join(command[1:])}: {done.stderr.decode(errors='replace')[-400:]}")
    return done.stdout


def clip(out, seconds=20, size="320x180", rate=24, gop=48, audio=True, video=("-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"),
         before=(), after=()):
    """A test pattern with a tone, the good file everything else is made from."""
    sound = ["-f", "lavfi", "-i", f"sine=frequency=440:duration={seconds}:sample_rate=48000"] if audio else []
    codec = ["-c:a", "aac", "-b:a", "64k"] if audio else []
    ffmpeg(*before, "-f", "lavfi", "-i", f"testsrc2=size={size}:rate={rate}:duration={seconds}", *sound, *video, "-g", gop, *codec, *after, out=out)
    return out


def mangle(source, out, change):
    data = bytearray(pathlib.Path(source).read_bytes())
    pathlib.Path(out).write_bytes(bytes(change(data) if change else data))
    return out


def cut(percent):
    return lambda data: data[:len(data) * percent // 100]


def zero(start, end):
    """Overwrites the share of the file between two fractions with zeros."""
    def change(data):
        a, b = int(len(data) * start), int(len(data) * end)
        data[a:b] = bytes(b - a)
        return data
    return change


def flips(seed, count, start=0.0, end=1.0):
    def change(data):
        chance = random.Random(seed)
        low, high = int(len(data) * start), max(int(len(data) * end), 1)
        for _ in range(count):
            at = chance.randrange(low, max(high, low + 1))
            data[at] ^= 1 << chance.randrange(8)
        return data
    return change


def boxes(data, start=0, end=None):
    end = len(data) if end is None else end
    while start + 8 <= end:
        size = struct.unpack(">I", data[start:start + 4])[0]
        head = 8
        if size == 1:
            size, head = struct.unpack(">Q", data[start + 8:start + 16])[0], 16
        elif size == 0:
            size = end - start
        if size < head:
            return
        yield bytes(data[start + 4:start + 8]), start, head, min(size, end - start)
        start += size


def box(data, *path):
    start, end = 0, len(data)
    for name in path:
        found = next(((at, head, size) for kind, at, head, size in boxes(data, start, end) if kind == name), None)
        if not found:
            raise KeyError(name)
        at, head, size = found
        start, end = at + head, at + size
    return at, head, size


def box_size(path, value):
    def change(data):
        at, _, _ = box(data, *path)
        data[at:at + 4] = struct.pack(">I", value)
        return data
    return change


def no_moov(data):
    at, _, size = box(data, b"moov")
    del data[at:at + size]
    return data


def mp4_absurd_duration(data):
    for path in ([b"moov", b"mvhd"], [b"moov", b"trak", b"mdia", b"mdhd"]):
        at, head, _ = box(data, *path)
        where = at + head + 16
        data[where:where + 4] = struct.pack(">I", 0xFFFFFFF0)
    return data


def vint_at(data, at):
    """Length of the EBML number that starts here."""
    return 9 - data[at].bit_length()


def mkv_size(marker, value):
    """Replaces the length of the first element with this ID, keeping the width of the field."""
    def change(data):
        at = data.find(marker, 64) + len(marker)
        width = vint_at(data, at)
        number = (1 << (7 * width)) - 1 if value is None else (1 << (7 * width)) - 2 if value < 0 else value
        data[at:at + width] = (number | 1 << (7 * width)).to_bytes(width, "big")
        return data
    return change


def mkv_cues(lie):
    def change(data):
        chance = random.Random(SEED)
        cues = data.rfind(b"\x1c\x53\xbb\x6b")
        if lie == "missing":
            return data[:cues]
        if lie == "broken":
            for at in range(cues + 6, len(data), 3):
                data[at] = chance.randrange(256)
            return data
        at = cues
        while (at := data.find(b"\xb3", at + 1)) > 0:
            width = data[at + 1] & 0x7F
            if data[at + 1] & 0x80 and 0 < width <= 4 and at + 2 + width <= len(data):
                data[at + 2:at + 2 + width] = bytes(chance.randrange(256) for _ in range(width))
        return data
    return change


def mkv_absurd_duration(data):
    at = data.find(b"\x44\x89\x88")
    data[at + 3:at + 11] = struct.pack(">d", 1e13)
    return data


def lose_packets(data):
    chance = random.Random(SEED)
    return b"".join(data[i:i + 188] for i in range(0, len(data), 188) if chance.random() > 0.05)


def join(out, *pieces):
    out.write_bytes(b"".join(p.read_bytes() for p in pieces))
    return out


def ts(out, offset=0.0, seconds=8, size="320x180", pix="yuv420p", channels=2):
    return clip(out, seconds=seconds, size=size, video=("-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", pix),
                after=("-ac", channels, "-muxdelay", 0, "-muxpreload", 0, "-output_ts_offset", offset, "-f", "mpegts"))


def srt(cues):
    def stamp(ms):
        return f"{ms // 3600000:02}:{ms // 60000 % 60:02}:{ms // 1000 % 60:02},{ms % 1000:03}"
    return "".join(f"{n + 1}\n{stamp(a)} --> {stamp(b)}\n{text}\n\n" for n, (a, b, text) in enumerate(cues))


PLAIN = srt([(500, 3000, "First line"), (4000, 7000, "Second <i>line</i>"), (9000, 12000, "Third")])


def subtitle_files(base_sup=None):
    """{case name: (extension, bytes)} of subtitle files a library may hold."""
    chance = random.Random(SEED)
    hostile = [(1000, 3000, "<script>alert(1)</script>Hello"), (3000, 5000, '<img src=x onerror="alert(1)">there'), (5000, 7000, "{\\p1}m 0 0 l 99999 99999{\\p0}")]
    return {
        "sub-empty": ("srt", b""),
        "sub-cut": ("srt", PLAIN.encode()[:47]),
        "sub-utf16": ("srt", PLAIN.encode("utf-16")),
        "sub-utf16-odd": ("srt", PLAIN.encode("utf-16")[:-1]),
        "sub-latin1": ("srt", srt([(1000, 4000, "Ça été très froid, déjà")]).encode("latin-1")),
        "sub-mixed": ("srt", PLAIN.encode() + srt([(13000, 14000, "été")]).encode("latin-1") + "日本語".encode()),
        "sub-random": ("srt", bytes(chance.randrange(256) for _ in range(4000))),
        "sub-overlap": ("srt", srt([(1000 + i, 19000 + i, f"overlap {i}") for i in range(30000)]).encode()),
        "sub-negative": ("srt", b"1\n-00:00:05,000 --> 00:00:02,000\nbefore the start\n\n2\n00:00:03,000 --> 00:00:01,000\nbackwards\n\n3\n00:00:04,000 --> 00:00:06,000\nfine\n"),
        "sub-order": ("srt", srt([(9000, 11000, "late"), (1000, 3000, "early"), (5000, 7000, "middle")]).encode()),
        "sub-huge": ("srt", srt([(i * 2, i * 2 + 1, f"line {i}") for i in range(100_000)]).encode()),
        "sub-script": ("srt", srt(hostile).encode()),
        "sub-longline": ("srt", srt([(1000, 9000, "word " * 200_000)]).encode()),
        "sub-ass-nosections": ("ass", b"Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,no header at all\n"),
        "sub-ass-noformat": ("ass", b"[Events]\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,no format line\nDialogue: 1\n"),
        "sub-ass-cut": ("ass", b"[Script Info]\n[V4+ Styles]\nStyle: Default,\n[Events]\nFormat: Layer, Start, End, Text\nDialogue: 0,0:00:01.00,0:0"),
        "sub-vtt-junk": ("vtt", b"WEBVTT\n\nNOTE x\n\n99:99:99.999 --> 1\n<c.x>y\n\n00:01.000 --> 00:02.000 position:-50%\n\x00\x01ok\n"),
        "sub-pgs-cut": ("sup", b"PG\x00\x00\x00\x00\x00\x00\x00\x00\x16\x00\x13\x01\x40\x00\xb4\x10"),
    }


def png(width, height, rows=None):
    """A greyscale PNG; `rows` below the height makes one whose data stops early."""
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    packer = zlib.compressobj(9)
    row = bytes(width + 1)
    body = b"".join(packer.compress(row) for _ in range(height if rows is None else rows)) + packer.flush()
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)) + chunk(b"IDAT", body) + chunk(b"IEND", b"")


def pictures(work):
    jpeg = work / "good.jpg"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360", "-frames:v", 1, out=jpeg)
    gif = work / "good.gif"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=160x90:rate=10:duration=2", out=gif)
    svg = b'<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"><script>alert(2)</script></svg>'
    return {
        "good.jpg": jpeg.read_bytes(),
        "cut.jpg": jpeg.read_bytes()[:len(jpeg.read_bytes()) // 3],
        "header-only.jpg": jpeg.read_bytes()[:20],
        "liar.png": png(20000, 20000, rows=1),
        "bomb.png": png(9900, 9900),
        "vast.png": png(30000, 30000, rows=1),
        "zero.jpg": b"",
        "script.jpg": svg,
        "text.png": b"this is not a picture\n" * 100,
        "animated.gif": gif.read_bytes(),
    }


def synchsafe(n):
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])


def id3(frames, claimed=None):
    body = b"".join(kind + synchsafe(len(data) if size is None else size) + b"\0\0" + data for kind, data, size in frames)
    return b"ID3\x04\x00\x00" + synchsafe(len(body) if claimed is None else claimed) + body


def music(work):
    plain = work / "plain.mp3"
    ffmpeg("-f", "lavfi", "-i", "sine=duration=3", "-c:a", "libmp3lame", "-id3v2_version", 0, "-write_id3v1", 0, out=plain)
    sound = plain.read_bytes()
    title = (b"TIT2", b"\x03A title", None)
    cover = (b"APIC", b"\x03image/png\x00\x03\x00" + png(6000, 6000), None)
    return {
        "good": id3([title, (b"TPE1", b"\x03Someone", None), (b"TALB", b"\x03Record", None)]) + sound,
        "frame-too-long": id3([(b"TIT2", b"\x03abc", 0x0FFFFFFF)]) + sound,
        "tag-too-long": id3([title], claimed=0x0FFFFFFF) + sound,
        "tag-too-short": id3([title], claimed=3) + sound,
        "bad-utf8": id3([(b"TIT2", b"\x03\xff\xfe\xc0", None), (b"TPE1", b"\x01\xff", None), (b"TRCK", b"\x0399999999999999999999/0", None),
                         (b"TDRC", b"\x03-9999999999", None)]) + sound,
        "huge-cover": id3([title, cover]) + sound,
        "cut-cover": (id3([cover]) + sound)[:200],
        "no-sound": id3([title]),
        "noise": bytes(random.Random(SEED).randrange(256) for _ in range(50_000)),
    }


class Case:
    """One film folder. `expect` is "play" (must play), "no" (must be refused) or "any" (either, but cleanly)."""

    def __init__(self, name, expect, build, ext="mp4", sound=True, picture=True):
        self.name, self.expect, self.build, self.ext, self.sound, self.picture = name, expect, build, ext, sound, picture


def film_cases(work):
    """The base files are made once; each case then writes its own file at the path it is given."""
    base = work / "base"
    base.mkdir(parents=True, exist_ok=True)
    mp4 = clip(base / "fast.mp4", after=("-movflags", "+faststart"))
    tail = clip(base / "tail.mp4")
    mkv = clip(base / "base.mkv")
    avi = clip(base / "base.avi", video=("-c:v", "mpeg4", "-q:v", "5"))
    stream = ts(base / "base.ts", seconds=20)
    long = clip(base / "long.mp4", seconds=60, after=("-movflags", "+faststart"))
    feature = clip(base / "feature.mp4", seconds=900, after=("-movflags", "+faststart"))
    jpeg = base / "cover.jpg"
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=64x64", "-frames:v", 1, out=jpeg)

    def of(source, change=None):
        return lambda out: mangle(source, out, change)

    def raw(data):
        return lambda out: out.write_bytes(data)

    def made(**options):
        return lambda out: clip(out, **options)

    def x264(pix="yuv420p", *extra):
        return ("-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", pix, *extra)

    def pieces(*parts):
        return lambda out: join(out, *[ts(base / f"{out.stem}-{i}.ts", **p) for i, p in enumerate(parts)])

    def many_tracks(out):
        subtitles = base / "tracks.srt"
        subtitles.write_text(PLAIN)
        maps = ["-map", "0:v"] + ["-map", "1:a"] * 30 + ["-map", "2:s"] * 40
        ffmpeg("-i", mp4, "-f", "lavfi", "-i", "sine=duration=20", "-i", subtitles, *maps, "-c:v", "copy", "-c:a", "aac", "-b:a", "32k", "-c:s", "srt", out=out)

    def late_sound(out):
        ffmpeg("-i", mp4, "-itsoffset", 8, "-i", mp4, "-map", "0:v", "-map", "1:a", "-c", "copy", out=out)

    def short_sound(out):
        ffmpeg("-i", mp4, "-t", 6, "-i", mp4, "-map", "0:v", "-map", "1:a", "-c", "copy", out=out)

    def piped(out):
        out.write_bytes(ffmpeg("-i", mp4, "-c", "copy", "-f", "matroska", "pipe:1"))

    def rotated(out):
        ffmpeg("-display_rotation", 90, "-i", mp4, "-c", "copy", out=out)

    def cover_first(out):
        ffmpeg("-i", jpeg, "-i", mp4, "-map", "0", "-map", "1", "-c", "copy", "-disposition:v:0", "attached_pic", out=out)

    def data_stream(out):
        ffmpeg("-i", mp4, "-map", "0", "-c", "copy", "-timecode", "01:00:00:00", out=out)

    good = [Case("good", "play", of(mp4))]
    broken = [
        Case("zero-bytes", "no", raw(b""), "mkv"),
        Case("one-byte", "no", raw(b"\x1a"), "mkv"),
        Case("text-as-mkv", "no", raw(b"Sorry, this download link has expired.\n" * 500), "mkv"),
        Case("jpeg-as-mkv", "any", of(jpeg), "mkv", sound=False),
        Case("html-as-mp4", "no", raw(b"<html><body>404</body></html>"), "mp4"),
        Case("noise-as-mp4", "no", raw(bytes(random.Random(SEED).randrange(256) for _ in range(200_000)))),
        Case("mp4-named-mkv", "play", of(mp4), "mkv"),
        Case("mkv-named-mp4", "play", of(mkv), "mp4"),
        Case("cut10-fast", "any", of(mp4, cut(10))),
        Case("cut50-fast", "play", of(mp4, cut(50))),
        Case("cut-long-film", "play", of(feature, cut(50))),
        Case("cut99-fast", "play", of(mp4, cut(99))),
        Case("cut50-mkv", "play", of(mkv, cut(50)), "mkv"),
        Case("cut50-ts", "play", of(stream, cut(50)), "ts"),
        Case("cut-no-moov", "no", of(tail, cut(60))),
        Case("moov-removed", "no", of(tail, no_moov)),
        Case("moov-cut", "no", of(tail, lambda d: d[:len(d) - 300])),
        Case("moov-size-0", "any", of(mp4, box_size([b"moov"], 0))),
        Case("mvhd-size-1", "any", of(mp4, box_size([b"moov", b"mvhd"], 1))),
        Case("trak-size-huge", "any", of(mp4, box_size([b"moov", b"trak"], 0xFFFFFFF0))),
        Case("trak-size-negative", "any", of(mp4, box_size([b"moov", b"trak"], 0x80000000))),
        Case("stbl-size-0", "any", of(mp4, box_size([b"moov", b"trak", b"mdia", b"minf", b"stbl"], 0))),
        Case("mdat-size-huge", "any", of(mp4, box_size([b"mdat"], 0xFFFFFFF0))),
        Case("mkv-cues-broken", "play", of(mkv, mkv_cues("broken")), "mkv"),
        Case("mkv-cues-missing", "play", of(mkv, mkv_cues("missing")), "mkv"),
        Case("mkv-cues-lying", "play", of(mkv, mkv_cues("lying")), "mkv"),
        Case("mkv-cluster-unknown", "play", of(mkv, mkv_size(b"\x1f\x43\xb6\x75", None)), "mkv"),
        Case("mkv-cluster-past-end", "any", of(mkv, mkv_size(b"\x1f\x43\xb6\x75", -1)), "mkv"),
        Case("mkv-tracks-past-end", "any", of(mkv, mkv_size(b"\x16\x54\xae\x6b", -1)), "mkv"),
        Case("avi-no-index", "play", of(avi, lambda d: d[:d.rfind(b"idx1")]), "avi"),
        Case("ts-mid-packet", "play", of(stream, lambda d: d[77:]), "ts"),
        Case("ts-lost-packets", "play", of(stream, lose_packets), "ts"),
        Case("ts-clock-wraps", "play", lambda out: ts(out, offset=WRAP_SECONDS, seconds=20), "ts"),
        Case("damaged-middle", "play", of(long, zero(0.4, 0.55))),
        Case("damaged-middle-mkv", "play", lambda out: mangle(clip(base / "long.mkv", seconds=60), out, zero(0.4, 0.55)), "mkv"),
        *[Case(f"flip-header-{n}", "any", of(mp4, flips(SEED + n, 6, 0.0, 0.08))) for n in range(5)],
        *[Case(f"flip-mkv-head-{n}", "any", of(mkv, flips(SEED + n, 6, 0.0, 0.03)), "mkv") for n in range(5)],
        *[Case(f"flip-index-{n}", "any", of(tail, flips(SEED + n, 6, 0.9, 1.0))) for n in range(5)],
        *[Case(f"flip-picture-{n}", "play", of(mp4, flips(SEED + n, 300, 0.2, 0.95))) for n in range(5)],
    ]
    timing = [
        Case("one-keyframe", "play", made(gop=100000, video=x264("yuv420p", "-sc_threshold", "0"))),
        Case("keyframes-60s-apart", "play", made(seconds=150, size="160x90", gop=1440, video=x264("yuv420p", "-sc_threshold", "0")), "mkv"),
        Case("variable-rate", "play", made(after=("-vf", "setpts='(N+if(gt(mod(N,48),24),12,0))/24/TB'", "-fps_mode", "vfr")), "mkv"),
        Case("time-jumps-forward", "play", pieces({}, {"offset": 3000}), "ts"),
        Case("time-jumps-back", "play", pieces({"offset": 3000}, {}), "ts"),
        Case("time-repeats", "play", pieces({}, {}), "ts"),
        Case("negative-start", "play", lambda out: ffmpeg("-i", mp4, "-c", "copy", "-avoid_negative_ts", "disabled", "-output_ts_offset", -5, out=out), "mkv"),
        Case("sound-starts-late", "play", late_sound),
        Case("sound-ends-early", "play", short_sound),
        Case("no-duration", "play", piped, "mkv"),
        Case("absurd-duration-mkv", "any", of(mkv, mkv_absurd_duration), "mkv"),
        Case("absurd-duration-mp4", "any", of(mp4, mp4_absurd_duration)),
    ]
    shapes = [
        Case("size-changes", "play", pieces({}, {"size": "640x360"}), "ts"),
        Case("pixels-change", "play", pieces({}, {"pix": "yuv444p"}), "ts"),
        Case("channels-change", "play", pieces({}, {"channels": 6}), "ts"),
        Case("size-1x1", "any", made(size="16x16", video=("-vf", "scale=1:1", "-c:v", "ffv1", "-pix_fmt", "gray")), "mkv"),
        Case("size-2x2", "any", made(size="16x16", video=("-vf", "scale=2:2", *x264()))),
        Case("size-853x479", "play", made(size="854x480", video=("-vf", "crop=853:479:0:0", *x264("yuv444p")))),
        Case("size-very-wide", "play", made(size="4096x64")),
        Case("size-very-tall", "play", made(size="64x2048")),
        Case("rotated", "play", rotated),
        Case("ten-bit", "play", made(video=x264("yuv420p10le"))),
        Case("four-four-four", "play", made(video=x264("yuv444p"))),
        Case("interlaced", "play", made(video=x264("yuv420p", "-flags", "+ildct+ilme", "-vf", "setfield=tff"))),
        Case("half-a-second", "play", made(seconds=0.5)),
        Case("no-sound", "play", made(audio=False), sound=False),
        Case("sound-only", "any", lambda out: ffmpeg("-i", mp4, "-vn", "-c", "copy", out=out), picture=False),
        Case("many-tracks", "play", many_tracks, "mkv"),
        Case("cover-art-first", "play", cover_first),
        Case("data-stream", "play", data_stream),
    ]
    return good + broken + timing + shapes, mp4


def lay_out(cases, library, only=None):
    """Writes each case into its own "Name (2001)" folder and returns {name: (case, path)}."""
    made = {}
    for case in cases:
        if only and only not in case.name and case.name != "good":
            continue
        folder = library / f"{case.name} (2001)"
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / f"{case.name} (2001).{case.ext}"
        case.build(path)
        made[case.name] = (case, path)
    return made


def hostile_names(library, good):
    """Copies of a good film under names that trip up path handling. Returns {case name: path} of those that must be listed."""
    names = {
        "name-250-bytes": "L" * 243 + " (2001).mp4",
        "name-emoji": "\U0001F3AC film \U0001F600 (2001).mp4",
        "name-newline": "two\nlines (2001).mp4",
        "name-dash": "-i (2001).mp4",
        "name-percent": "100% %s %n %x (2001).mp4",
        "name-quotes": "a \"quoted\" 'name' `x` $(true) ;& (2001).mp4",
        "name-dots": "%2e%2e%2f%2e%2e (2001).mp4",
        "name-composed": "café (2001).mp4",
        "name-decomposed": "cafe\u0301 decomposed (2001).mp4",
        "name-protocol": "concat:http (2001).mp4",
        "name-hash-query": "why? #1 & a=b+c (2001).mp4",
    }
    made = {}
    for case, name in names.items():
        folder = library / case
        folder.mkdir(parents=True, exist_ok=True)
        shutil.copy(good, folder / name)
        made[case] = folder / name
    nested = library / "folder.mkv"
    nested.mkdir(exist_ok=True)
    shutil.copy(good, nested / "inside a folder named like a film (2001).mp4")
    made["name-folder-like-film"] = nested / "inside a folder named like a film (2001).mp4"
    return made


def hostile_files(library, good, outside):
    """Links that loop, dangle or leave the library, an unreadable file and named pipes."""
    odd = library / "odd"
    odd.mkdir(parents=True, exist_ok=True)
    os.symlink(odd, odd / "loop")
    os.symlink(library, odd / "up")
    os.symlink("loop.mkv", odd / "loop.mkv")
    os.symlink("/nonexistent/film.mkv", odd / "dangling (2001).mkv")
    os.symlink("/dev/zero", odd / "zero device (2001).mkv")
    outside.mkdir(parents=True, exist_ok=True)
    shutil.copy(good, outside / "outside (2001).mp4")
    os.symlink(outside, odd / "linked outside")
    locked = odd / "unreadable (2001).mp4"
    shutil.copy(good, locked)
    locked.chmod(0)
    os.mkfifo(odd / "pipe (2001).mkv")
    traps = library / "pipes beside a film (2001)"
    traps.mkdir()
    shutil.copy(good, traps / "pipes beside a film (2001).mp4")
    for name in ("pipes beside a film (2001).en.srt", "pipes beside a film (2001).nfo", "poster.jpg", "fanart.jpg", "theme.mp3"):
        os.mkfifo(traps / name)
    ignore = library / "piped ignore file"
    ignore.mkdir()
    os.mkfifo(ignore / ".plexignore")
    shutil.copy(good, ignore / "beside a piped ignore (2001).mp4")
    zeros = library / "endless sidecar (2001)"
    zeros.mkdir()
    shutil.copy(good, zeros / "endless sidecar (2001).mp4")
    for name in ("endless sidecar (2001).en.srt", "endless sidecar (2001).nfo", "poster.jpg"):
        os.symlink("/dev/zero", zeros / name)
