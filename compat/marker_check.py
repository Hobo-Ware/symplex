#!/usr/bin/env python3
"""Build media with known intros and end credits, let an empty SymPlex find them, and compare the times.

usage: marker_check.py [--films DIR] [--work DIR] [--binary PATH] [--port N] [--speed] [--url URL --folders DIR]

DIR for --films holds the Blender open movies, one folder each, named "Title (Year)". The episodes are cut from
their sound, with one stretch of it put in as a title theme at a different place in each.
"""
import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from typing import NamedTuple

ROOT = pathlib.Path(__file__).resolve().parent.parent
HOME = pathlib.Path.home()
INTRO_SLACK, CREDITS_SLACK = 1.0, 3.0
# A dead port, so the server under test cannot reach any outside service.
OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}

BBB = "Big Buck Bunny (2008)/Big Buck Bunny (2008).mov"
CAM = "Caminandes Llamigos (2016)/Caminandes Llamigos (2016).mp4"
SINTEL = "Sintel (2010)/Sintel (2010).mkv"
SPRING = "Spring (2019)/Spring (2019).mkv"
TEARS = "Tears of Steel (2012)/Tears of Steel (2012).mkv"

# Where the credits of each film start and stop, in seconds, read off its frames by eye.
FILM_CREDITS = {
    BBB: [(490.0, 580.5, False)],
    CAM: [(139.5, 150.1, True)],
    SINTEL: [(747.5, 888.0, True)],
    SPRING: [(418.0, 464.1, True)],
    TEARS: [(589.0, 709.5, False)],
}

THEME = (SINTEL, 400, 445)
SECOND_THEME = (SPRING, 200, 232)
END_MUSIC = (TEARS, 600, 640)
AAC = ["-c:a", "aac", "-b:a", "192k"]
THIN_AAC = ["-c:a", "aac", "-b:a", "48k", "-ac", "1"]
MP3 = ["-c:a", "libmp3lame", "-b:a", "96k", "-ar", "44100"]


def cut(film, start, end, volume=None):
    return (film, start, end, volume)

class Episode(NamedTuple):
    pieces: list
    sound: list
    intro: tuple | None = None
    credits: tuple | None = None


EPISODES = {
    "Lantern Road": {
        (1, 1): Episode([cut(BBB, 0, 20), cut(*THEME), cut(BBB, 20, 200)], AAC, (20.0, 65.0)),
        (1, 2): Episode([cut(SINTEL, 0, 63.5), cut(*THEME), cut(SINTEL, 63.5, 250)], AAC, (63.5, 108.5)),
        (1, 3): Episode([cut(TEARS, 0, 5), cut(*THEME), cut(TEARS, 5, 220)], THIN_AAC, (5.0, 50.0)),
        (1, 4): Episode([cut(TEARS, 220, 290.3), cut(*THEME), cut(TEARS, 290.3, 470)], MP3, (70.3, 115.3)),
        (1, 5): Episode([cut(SINTEL, 560, 800)], AAC),
        (1, 6): Episode([cut(BBB, 200, 240), cut(*THEME, volume="-26dB"), cut(BBB, 240, 420)], AAC, (40.0, 85.0)),
        (1, 7): Episode([cut(*THEME), cut(BBB, 420, 596), cut(CAM, 0, 60)], AAC, (0.0, 45.0)),
        (2, 1): Episode([cut(SPRING, 0, 30), cut(*SECOND_THEME), cut(SPRING, 30, 190), cut(*END_MUSIC)], AAC, (30.0, 62.0), (222.0, 262.0)),
        (2, 2): Episode([cut(TEARS, 470, 560), cut(*SECOND_THEME), cut(TEARS, 640, 734), cut(*END_MUSIC)], AAC, (90.0, 122.0), (216.0, 256.0)),
        (2, 3): Episode([cut(SPRING, 232, 300), cut(*SECOND_THEME), cut(SPRING, 300, 418), cut(*END_MUSIC)], THIN_AAC, (68.0, 100.0), (218.0, 258.0)),
    },
    "No Title Theme": {
        (1, 1): Episode([cut(SINTEL, 100, 340)], AAC),
        (1, 2): Episode([cut(SINTEL, 100, 340)], AAC),
        (1, 3): Episode([cut(CAM, 0, 150)], AAC),
    },
}


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-y", *map(str, args)], check=True, timeout=3600)


def length(pieces):
    return sum(end - start for _, start, end, _ in pieces)


def episode(films, target, pieces, sound):
    inputs, chains = [], []
    for at, (film, start, end, volume) in enumerate(pieces):
        inputs += ["-ss", start, "-t", end - start, "-i", films / film]
        level = f",volume={volume}" if volume else ""
        chains.append(f"[{at + 1}:a:0]aresample=48000,aformat=channel_layouts=stereo,apad,atrim=0:{end - start}{level}[a{at}]")
    joined = "".join(f"[a{i}]" for i in range(len(pieces)))
    graph = ";".join(chains) + f";{joined}concat=n={len(pieces)}:v=0:a=1[a]"
    picture = ["-f", "lavfi", "-t", length(pieces), "-i", "testsrc2=size=320x180:rate=24"]
    ffmpeg(*picture, *inputs, "-filter_complex", graph, "-map", "0:v", "-map", "[a]", "-c:v", "libx264", "-preset", "ultrafast",
           "-pix_fmt", "yuv420p", *sound, "-shortest", target)


def clone(source, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    if subprocess.run(["cp", "-c", source, target], capture_output=True).returncode != 0:
        shutil.copy(source, target)


def episode_path(media, show, season, number):
    return media / "Shows" / show / f"Season {season:02}" / f"{show} - S{season:02}E{number:02}.mkv"


def build(films, media):
    for film in FILM_CREDITS:
        if not (media / "Films" / film).exists():
            clone(films / film, media / "Films" / film)
    for show, episodes in EPISODES.items():
        for (season, number), (pieces, sound, _, _) in episodes.items():
            target = episode_path(media, show, season, number)
            if not target.exists():
                target.parent.mkdir(parents=True, exist_ok=True)
                part = target.with_suffix(".part.mkv")
                episode(films, part, pieces, sound)
                part.rename(target)
    pattern = media / "Films" / "Test Pattern (2001)" / "Test Pattern (2001).mkv"
    if not pattern.exists():
        pattern.parent.mkdir(parents=True, exist_ok=True)
        ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24", "-f", "lavfi", "-i", "sine=frequency=440", "-t", 200,
               "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", pattern)


def build_long_season(films, media, work, count=10):
    """Forty-four minute episodes at 1080p: Sintel's picture three times over. The sound around the theme plays at
    a different speed and pitch in each, so that the theme is the only thing two episodes share."""
    folder = media / "Shows" / "Long Haul" / "Season 01"
    folder.mkdir(parents=True, exist_ok=True)
    picture = work / "long-picture.mkv"
    if not picture.exists():
        ffmpeg("-i", films / SINTEL, "-an", "-sn", "-vf", "scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:-1:-1",
               "-c:v", "h264_videotoolbox", "-b:v", "2500k", "-g", 96, picture)
    listing = work / "long-picture.txt"
    listing.write_text("".join(f"file '{picture}'\n" for _ in range(3)))
    total = 3 * 888
    sources = [(BBB, 0, 596), (SINTEL, 0, 390), (SPRING, 0, 199), (TEARS, 0, 599), (SINTEL, 450, 740), (CAM, 0, 135), (SPRING, 240, 415)]
    for number in range(1, count + 1):
        target = folder / f"Long Haul - S01E{number:02}.mkv"
        if target.exists():
            continue
        before = 40 + 17 * number
        pieces, have, at = [], 0.0, number
        while have < total - 45:
            film, start, end = sources[at % len(sources)]
            shift = (number * 37 + at * 11) % 90
            take = min(end - start - shift, total - 45 - have, 120 + (number * 13 + at * 29) % 70)
            pieces.append(cut(film, start + shift, start + shift + take))
            have, at = have + take, at + 3
        first, spent = [], 0.0
        while spent + (pieces[0][2] - pieces[0][1]) <= before:
            piece = pieces.pop(0)
            first.append(piece)
            spent += piece[2] - piece[1]
        film, start, end, _ = pieces.pop(0)
        head, tail = cut(film, start, start + before - spent), cut(film, start + before - spent, end)
        sound = first + [head, cut(*THEME), tail] + pieces
        track = work / f"long-{number}.m4a"
        inputs, chains = [], []
        for at, (name, start, end, _) in enumerate(sound):
            rate = 1.0 if (name, start, end) == THEME else 0.65 + 0.07 * number
            inputs += ["-ss", start, "-t", (end - start) * rate, "-i", films / name]
            speed = f"asetrate={round(48000 * rate)},aresample=48000,"
            chains.append(f"[{at}:a:0]aresample=48000,aformat=channel_layouts=stereo,{speed}apad,atrim=0:{end - start}[a{at}]")
        graph = ";".join(chains) + ";" + "".join(f"[a{i}]" for i in range(len(sound))) + f"concat=n={len(sound)}:v=0:a=1[a]"
        ffmpeg(*inputs, "-filter_complex", graph, "-map", "[a]", "-c:a", "aac", "-b:a", "128k", track)
        part = target.with_suffix(".part.mkv")
        ffmpeg("-f", "concat", "-safe", "0", "-i", listing, "-i", track, "-map", "0:v", "-map", "1:a", "-c", "copy", part)
        part.rename(target)
        track.unlink()


class Server:
    def __init__(self, url):
        self.url = url

    def call(self, path, method="GET", **query):
        address = self.url + path + ("?" + urllib.parse.urlencode(query) if query else "")
        request = urllib.request.Request(address, method=method, headers={"Accept": "application/json", "X-Plex-Client-Identifier": "marker-check"})
        try:
            with urllib.request.urlopen(request, timeout=60) as reply:
                body = reply.read()
                return reply.status, json.loads(body).get("MediaContainer", {}) if body.startswith(b"{") else {}
        except urllib.error.HTTPError as error:
            return error.code, {}

    def wait_until_idle(self, limit=900):
        quiet, started = 0, time.time()
        while quiet < 8:
            if time.time() - started > limit:
                raise SystemExit("the server never went idle")
            quiet = quiet + 1 if not self.call("/activities")[1].get("Activity") else 0
            time.sleep(0.5)
        return time.time() - started - 4

    def library(self, name, kind, folder):
        found = [s for s in self.call("/library/sections")[1].get("Directory", []) if s["title"] == name]
        if found:
            return found[0]["key"]
        status, made = self.call("/library/sections", "POST", name=name, type=kind, location=folder, language="en-US",
                                 agent="tv.plex.agents.none", scanner="Plex Video Files" if kind == "movie" else "Plex TV Series")
        if status not in (200, 201):
            raise SystemExit(f"could not add library {name}: {status}")
        return made["Directory"][0]["key"]

    def markers(self, section, kind):
        """{file name: (rating key, [marker, ...])} for every film or episode of a library."""
        out = {}
        for item in self.call(f"/library/sections/{section}/all", type=kind)[1].get("Metadata", []):
            full = self.call(f"/library/metadata/{item['ratingKey']}", includeMarkers=1)[1]["Metadata"][0]
            name = pathlib.Path(full["Media"][0]["Part"][0]["file"]).name
            out[name] = (item["ratingKey"], [m for m in full.get("Marker", []) if m["type"] in ("intro", "credits")])
        return out


def show_time(seconds):
    return f"{seconds:7.1f}"


def judge(label, kind, found, wanted, slack):
    """One printed line per marker, and whether it is right. `wanted` is a list of (start, end, final or None)."""
    mine = sorted((m["startTimeOffset"] / 1000, m["endTimeOffset"] / 1000, bool(m.get("final"))) for m in found if m["type"] == kind)
    good = len(mine) == len(wanted) and all(
        abs(f[0] - w[0]) <= slack and abs(f[1] - w[1]) <= slack and (w[2] is None or f[2] == w[2]) for f, w in zip(mine, wanted))
    if not mine and not wanted:
        return True
    told = lambda spans: ", ".join(f"{show_time(a)} to{show_time(b)}{' final' if f else ''}" for a, b, f in spans) or "none"
    print(f"  {'ok ' if good else 'BAD'} {kind:7} {label:30} true {told(wanted):36} found {told(mine)}")
    return good


def check(server):
    shows, films = server.shows, server.films
    results = []
    episodes = server.markers(shows, 4)
    for show, listed in EPISODES.items():
        for (season, number), (_, _, intro, credits) in listed.items():
            name = episode_path(pathlib.Path(), show, season, number).name
            label = name.removesuffix(".mkv")
            if name not in episodes:
                print(f"  BAD missing {label}")
                results.append(False)
                continue
            found = episodes[name][1]
            results.append(judge(label, "intro", found, [(*intro, False)] if intro else [], INTRO_SLACK))
            results.append(judge(label, "credits", found, [(*credits, True)] if credits else [], CREDITS_SLACK))
    movies = server.markers(films, 1)
    for film, wanted in {**FILM_CREDITS, "Test Pattern (2001)/Test Pattern (2001).mkv": []}.items():
        name = pathlib.Path(film).name
        found = movies.get(name, (None, []))[1]
        results.append(name in movies and judge(name.rsplit(".", 1)[0], "credits", found, wanted, CREDITS_SLACK))
        results.append(judge(name.rsplit(".", 1)[0], "intro", found, [], INTRO_SLACK))
    return results


def start(binary, work, port):
    data = work / "server-data"
    if data.exists():
        shutil.rmtree(data)
    data.mkdir(parents=True)
    log = open(work / "server.log", "wb")
    process = subprocess.Popen([binary, "--data-dir", data, "--port", str(port)], stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                               env={**os.environ, **OFFLINE})
    server = Server(f"http://localhost:{port}")
    for _ in range(100):
        time.sleep(0.2)
        if process.poll() is not None:
            raise SystemExit(f"the server stopped at once, see {work / 'server.log'}")
        try:
            if server.call("/identity")[0] == 200:
                return process, server
        except OSError:
            pass
    process.terminate()
    raise SystemExit("the server did not answer")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--films", type=pathlib.Path, default=HOME / "Documents/symplex/dl")
    parser.add_argument("--work", type=pathlib.Path, default=HOME / "Documents/symplex/run/markers-media")
    parser.add_argument("--binary", default=ROOT / "server/target/debug/symplex")
    parser.add_argument("--port", type=int, default=32514)
    parser.add_argument("--url", help="use a server that is already running")
    parser.add_argument("--speed", action="store_true", help="also time a season of ten 44 minute episodes")
    args = parser.parse_args()
    media = args.work / "media"
    build(args.films, media)
    if args.speed:
        build_long_season(args.films, args.work / "long", args.work)
    process, server = (None, Server(args.url)) if args.url else start(args.binary, args.work, args.port)
    try:
        server.films = server.library("Marker Films", "movie", str(media / "Films"))
        server.shows = server.library("Marker Shows", "show", str(media / "Shows"))
        time.sleep(1)
        print(f"scanned and marked in {server.wait_until_idle():.0f} s")
        results = check(server)
        before = {**server.markers(server.shows, 4), **server.markers(server.films, 1)}
        for task in ("ButlerTaskGenerateIntroMarkers", "ButlerTaskGenerateCreditsMarkers"):
            server.call(f"/butler/{task}", "POST")
        time.sleep(1)
        again = server.wait_until_idle()
        unchanged = before == {**server.markers(server.shows, 4), **server.markers(server.films, 1)}
        print(f"  {'ok ' if unchanged else 'BAD'} running the maintenance tasks again changed nothing ({again:.0f} s)")
        results.append(unchanged)
        if args.speed:
            long = server.library("Marker Speed", "show", str(args.work / "long" / "Shows"))
            time.sleep(1)
            took = server.wait_until_idle(3600)
            found = server.markers(long, 4)
            for name, (_, markers) in sorted(found.items()):
                number = int(name.removesuffix(".mkv")[-2:])
                results.append(judge(name.removesuffix(".mkv"), "intro", markers, [(40 + 17 * number, 85 + 17 * number, False)], INTRO_SLACK))
                results.append(judge(name.removesuffix(".mkv"), "credits", markers, [(2 * 888 + 747.5, 3 * 888.0, True)], CREDITS_SLACK))
            print(f"{len(found)} episodes of 44 minutes scanned, analysed and marked in {took:.0f} s")
        print(f"{sum(results)} of {len(results)} checks pass")
        return 0 if all(results) else 1
    finally:
        if process:
            process.terminate()
            process.wait(timeout=20)


if __name__ == "__main__":
    sys.exit(main())
