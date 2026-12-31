#!/usr/bin/env python3
"""Scan a media folder with an empty SymPlex and compare the result with a Plex server holding the same files.

usage: scan_check.py --plex URL [--binary PATH] [--media DIR] [--port N] [--keep DIR] [--server URL]

Items are paired by the files behind them, so titles that differ still line up and are reported.
"""
import argparse
import collections
import concurrent.futures
import json
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

ROOT = pathlib.Path(__file__).resolve().parent.parent
LEVELS = {"movie": [("movie", 1)], "show": [("show", 2), ("season", 3), ("episode", 4)],
          "artist": [("artist", 8), ("album", 9), ("track", 10)], "photo": [("photo album", 14), ("photo", 13)]}
ITEM_FIELDS = ["title", "year", "index", "parentIndex", "originallyAvailableAt"]
MEDIA_FIELDS = ["container", "videoCodec", "audioCodec", "width", "height", "videoResolution", "videoFrameRate", "audioChannels",
                "aspectRatio", "videoProfile", "audioProfile", "optimizedForStreaming", "has64bitOffsets", "duration", "bitrate"]
PART_FIELDS = ["size", "duration", "container", "videoProfile", "audioProfile"]
STREAM_FIELDS = ["streamType", "codec", "index", "channels", "languageTag", "default", "forced", "profile", "level", "width", "height",
                 "bitDepth", "chromaSubsampling", "chromaLocation", "colorRange", "frameRate", "refFrames", "scanType", "codedWidth",
                 "codedHeight", "samplingRate", "audioChannelLayout", "bitrate", "streamIdentifier", "hasScalingMatrix", "displayTitle"]
TOLERANCE = {"duration": 200, "bitrate": 0.02}


def call(base, path, method="GET", timeout=60):
    request = urllib.request.Request(base + path, method=method, headers={"Accept": "application/json", "X-Plex-Client-Identifier": "scan-check"})
    try:
        with urllib.request.urlopen(request, timeout=timeout) as reply:
            body = reply.read()
            return reply.status, json.loads(body)["MediaContainer"] if body.startswith(b"{") else {}
    except urllib.error.HTTPError as error:
        return error.code, {}


def sections(base):
    return call(base, "/library/sections")[1].get("Directory", [])


def list_level(base, section, number):
    return call(base, f"/library/sections/{section}/all?type={number}")[1].get("Metadata", [])


def photo_tree(base, section):
    """A photo library only lists its top folder, the rest hangs below it."""
    listed = {"photo album": [], "photo": []}
    waiting = call(base, f"/library/sections/{section}/all")[1].get("Metadata", [])
    while waiting:
        item = waiting.pop()
        if item.get("Media"):
            listed["photo"].append(item)
        else:
            listed["photo album"].append(item)
            children = call(base, f"/library/metadata/{item['ratingKey']}/children")[1].get("Metadata", [])
            waiting.extend(dict(c, parentRatingKey=item["ratingKey"]) for c in children)
    return listed


def detail(base, item):
    found = call(base, f"/library/metadata/{item['ratingKey']}")[1].get("Metadata", [])
    return found[0] if found else item


def collect(base, section):
    """Every item of one library as {(level, files): item}."""
    out = {}
    levels = LEVELS[section["type"]]
    if section["type"] == "photo":
        listed = photo_tree(base, section["key"])
    else:
        listed = {name: list_level(base, section["key"], number) for name, number in levels}
    playable = [i for name, _ in levels for i in listed[name] if i.get("Media")]
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        full = {i["ratingKey"]: i for i in pool.map(lambda i: detail(base, i), playable)}
    files = {key: tuple(sorted(p["file"] for m in i["Media"] for p in m["Part"])) for key, i in full.items()}
    below = collections.defaultdict(set)
    parents = {i["ratingKey"]: i.get("parentRatingKey") for name, _ in levels for i in listed[name]}
    for key, names in files.items():
        up = parents.get(key)
        while up:
            below[up].update(names)
            up = parents.get(up)
    for name, _ in levels:
        for item in listed[name]:
            key = item["ratingKey"]
            behind = files.get(key) or tuple(sorted(below.get(key, ())))
            index = item.get("index") if name in ("episode",) else None
            out[(name, behind, index)] = full.get(key, item)
    return out


def same(field, want, got):
    if field in TOLERANCE and isinstance(want, (int, float)) and isinstance(got, (int, float)):
        slack = TOLERANCE[field]
        return abs(want - got) <= (slack if slack >= 1 else max(want, 1) * slack)
    return str(want) == str(got)


def compare_fields(fields, want, got, label, wrong, context):
    for field in fields:
        if field in want or (field in got and field not in ("originallyAvailableAt",)):
            if not same(field, want.get(field), got.get(field)):
                wrong[f"{label}.{field}"].append((context, want.get(field), got.get(field)))


def compare_media(want, got, wrong, context):
    key = lambda m: tuple(sorted(p["file"] for p in m["Part"]))
    theirs, ours = sorted(want.get("Media", []), key=key), sorted(got.get("Media", []), key=key)
    if len(theirs) != len(ours):
        wrong["Media.count"].append((context, len(theirs), len(ours)))
    for a, b in zip(theirs, ours):
        compare_fields(MEDIA_FIELDS, a, b, "Media", wrong, context)
        for pa, pb in zip(a["Part"], b["Part"]):
            compare_fields(PART_FIELDS, pa, pb, "Part", wrong, context)
            sa, sb = pa.get("Stream", []), pb.get("Stream", [])
            if len(sa) != len(sb):
                wrong["Stream.count"].append((context, len(sa), len(sb)))
            for x, y in zip(sa, sb):
                compare_fields(STREAM_FIELDS, x, y, f"Stream{x.get('streamType')}", wrong, context)


def start(binary, data, port, media, log):
    process = subprocess.Popen([str(binary), "--data-dir", str(data), "--port", str(port), "--path-map", f"/data={media}",
                                "--transcode-dir", str(data / "transcode")], stdout=log, stderr=log)
    for _ in range(200):
        try:
            if call(f"http://localhost:{port}", "/identity", timeout=1)[0] == 200:
                return process
        except OSError:
            pass
        if process.poll() is not None:
            break
        time.sleep(0.05)
    stop(process)
    raise SystemExit(f"SymPlex did not start, see {log.name}")


def stop(process):
    process.terminate()
    try:
        process.wait(10)
    except subprocess.TimeoutExpired:
        process.kill()


def create_sections(base, wanted):
    """Through the API when the server can create libraries, otherwise False."""
    for section in wanted:
        query = urllib.parse.urlencode({"name": section["title"], "type": section["type"], "agent": section["agent"],
                                        "scanner": section["scanner"], "language": section["language"],
                                        "location": [l["path"] for l in section["Location"]]}, doseq=True)
        if call(base, f"/library/sections/all?{query}", "POST")[0] not in (200, 201):
            return False
    return True


def seed_sections(database, wanted):
    """Only ever used on the throwaway database this script just made."""
    numbers = {"movie": 1, "show": 2, "artist": 8, "photo": 13}
    now = int(time.time())
    with sqlite3.connect(database) as db:
        for s in wanted:
            db.execute("INSERT INTO library_sections (id,name,section_type,language,agent,scanner,uuid,created_at,updated_at,scanned_at) VALUES (?,?,?,?,?,?,?,?,?,0)",
                       (int(s["key"]), s["title"], numbers[s["type"]], s["language"], s["agent"], s["scanner"], str(uuid.uuid4()), now, now))
            for location in s["Location"]:
                db.execute("INSERT INTO section_locations (library_section_id,root_path) VALUES (?,?)", (int(s["key"]), location["path"]))


def wait_until_idle(base, limit=900):
    end = time.time() + limit
    quiet = 0
    while time.time() < end:
        busy = call(base, "/activities")[1].get("size", 0) or any(s.get("refreshing") for s in sections(base))
        quiet = 0 if busy else quiet + 1
        if quiet >= 3:
            return True
        time.sleep(0.2)
    return False


def wanted_sections(plex, skip):
    return [s for s in sections(plex) if not re.search(skip, s["title"])]


def report(plex, ours, show, skip):
    total = matched = exact = 0
    wrong = collections.defaultdict(list)
    for section in wanted_sections(plex, skip):
        other = next((s for s in sections(ours) if s["title"] == section["title"]), None)
        want = collect(plex, section)
        got = collect(ours, other) if other else {}
        by_level = collections.Counter(level for level, _, _ in want)
        found = collections.Counter()
        for key, item in want.items():
            total += 1
            if key not in got:
                wrong["missing item"].append((f"{section['title']}: {key[0]} {item.get('title')}", key[1][:1], None))
                continue
            matched += 1
            found[key[0]] += 1
            before = sum(map(len, wrong.values()))
            context = f"{section['title']}: {item.get('title')}"
            compare_fields(ITEM_FIELDS, item, got[key], key[0], wrong, context)
            compare_media(item, got[key], wrong, context)
            exact += before == sum(map(len, wrong.values()))
        for key, item in got.items():
            if key not in want:
                wrong["extra item"].append((f"{section['title']}: {key[0]} {item.get('title')}", None, key[1][:1]))
        print(f"{section['title']:12} " + "  ".join(f"{level} {found[level]}/{n}" for level, n in by_level.items()))
    print(f"\nitems matched {matched}/{total}, identical in every compared field {exact}/{total}")
    for name, cases in sorted(wrong.items(), key=lambda x: -len(x[1])):
        print(f"  {name}: {len(cases)}")
        for context, a, b in cases[:show]:
            print(f"      {context}: plex={a!r} symplex={b!r}")
    return matched == total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plex", default="http://localhost:32410")
    parser.add_argument("--binary", default=ROOT / "server/target/debug/symplex", type=pathlib.Path)
    parser.add_argument("--media", default=pathlib.Path.home() / "Documents/symplex/media", type=pathlib.Path)
    parser.add_argument("--port", default=32512, type=int)
    parser.add_argument("--keep", type=pathlib.Path, help="keep the data folder here (must not exist yet, or come from an earlier run)")
    parser.add_argument("--server", help="compare a SymPlex that is already running and scanned")
    parser.add_argument("--show", default=4, type=int)
    parser.add_argument("--skip", default="^zz", help="leave out Plex libraries whose name matches")
    args = parser.parse_args()
    if args.server:
        raise SystemExit(0 if report(args.plex, args.server, args.show, args.skip) else 1)

    data = args.keep or pathlib.Path(tempfile.mkdtemp(prefix="symplex-scan-check-"))
    data.mkdir(parents=True, exist_ok=True)
    fresh = not (data / "symplex.db").exists()
    base = f"http://localhost:{args.port}"
    wanted = wanted_sections(args.plex, args.skip)
    process = None
    try:
        with open(data / "server.log", "a") as log:
            process = start(args.binary, data, args.port, args.media, log)
            if fresh and not create_sections(base, wanted):
                stop(process)
                seed_sections(data / "symplex.db", wanted)
                process = start(args.binary, data, args.port, args.media, log)
            began = time.time()
            status = call(base, "/library/sections/all/refresh", "POST")[0]
            if status != 200:
                raise SystemExit(f"refresh answered {status}")
            if not wait_until_idle(base):
                raise SystemExit("still busy after 15 minutes")
            print(f"scan and lookup took {time.time() - began:.1f}s\n")
            ok = report(args.plex, base, args.show, args.skip)
    finally:
        if process:
            stop(process)
        if not args.keep:
            shutil.rmtree(data, ignore_errors=True)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
