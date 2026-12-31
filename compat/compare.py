#!/usr/bin/env python3
"""Replay recorded Plex requests against SymPlex and list every difference.

usage: compare.py RECORDING_DIR SERVER_URL [--only TEXT] [--show N] [--url NUMBER]
"""
import argparse
import collections
import concurrent.futures
import json
import re
import sys
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET

VOLATILE = {
    "version", "machineIdentifier", "friendlyName", "sourceTitle", "ownerFeatures", "updatedAt@root", "platformVersion", "uuid@Activity",
    "summary@Setting", "resourceSession", "startedAt", "score", "subscriptionFeatures", "host", "address", "refreshedAt@MetadataItem",
}
RANDOM_HUBS = re.compile(r"random|startwatching|toprated|topunwatched|by\.actor|genre|rediscover")
IMAGE_STAMP = re.compile(r"(/library/metadata/\d+/\w+/)\d+")


def fetch(base, url, kind):
    request = urllib.request.Request(base + url, headers={
        "X-Plex-Client-Identifier": "cap", "X-Plex-Product": "cap", "Accept": f"application/{kind}"})
    try:
        with urllib.request.urlopen(request, timeout=20) as reply:
            return reply.status, reply.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()
    except Exception as error:
        return 0, str(error).encode()


def scalar(value):
    return IMAGE_STAMP.sub(r"\1N", value) if isinstance(value, str) else value


def diff(want, got, path, out, parent=""):
    if isinstance(want, dict):
        if not isinstance(got, dict):
            out.append((path, "type", "object", type(got).__name__))
            return
        if parent == "Hub" and RANDOM_HUBS.search(str(want.get("hubIdentifier"))):
            keep = ("type", "context", "random")
            want = {k: v for k, v in want.items() if k in keep}
            got = {k: v for k, v in got.items() if k in keep}
        for key, value in want.items():
            if key in VOLATILE or f"{key}@{parent}" in VOLATILE:
                continue
            if key not in got:
                out.append((f"{path}.{key}", "missing", value if not isinstance(value, (dict, list)) else "...", None))
            else:
                diff(value, got[key], f"{path}.{key}", out, key)
        for key in got.keys() - want.keys():
            if key not in VOLATILE:
                value = got[key]
                out.append((f"{path}.{key}", "extra", None, value if not isinstance(value, (dict, list)) else "..."))
    elif isinstance(want, list):
        if not isinstance(got, list):
            out.append((path, "type", "list", type(got).__name__))
            return
        if len(want) != len(got):
            out.append((path + "[]", "length", len(want), len(got)))
        identity = next((k for k in ("ratingKey", "hubIdentifier", "id", "key") if want and isinstance(want[0], dict) and k in want[0]), None)
        if identity:
            theirs = {str(x.get(identity)): x for x in got if isinstance(x, dict)}
            if [str(x.get(identity)) for x in want] != [str(x.get(identity)) for x in got if isinstance(x, dict)] and len(want) == len(got):
                out.append((path + "[]", "order", None, None))
            for item in want:
                other = theirs.get(str(item.get(identity)))
                if other is not None:
                    diff(item, other, path + "[]", out, parent)
        else:
            for a, b in zip(want, got):
                diff(a, b, path + "[]", out, parent)
    elif isinstance(want, bool) != isinstance(got, bool) or isinstance(want, str) != isinstance(got, str):
        out.append((path, "type", want, got))
    elif scalar(want) != scalar(got):
        out.append((path, "value", want, got))


def xml_tree(raw):
    def walk(node):
        out = dict(node.attrib)
        for child in node:
            out.setdefault(child.tag, []).append(walk(child))
        return out
    root = ET.fromstring(raw)
    return {root.tag: walk(root)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("recording")
    ap.add_argument("server")
    ap.add_argument("--only", default="")
    ap.add_argument("--show", type=int, default=40)
    ap.add_argument("--url", type=int)
    ap.add_argument("--strict", action="store_true", help="also list fields that only SymPlex sends")
    ap.add_argument("--xml", action="store_true")
    args = ap.parse_args()
    index = json.load(open(f"{args.recording}/index.json"))["r"]
    kind = "xml" if args.xml else "json"
    jobs = [(int(n), r) for n, r in index.items() if args.only in r["url"] and (args.url is None or int(n) == args.url)]

    def check(job):
        number, record = job
        status, kind_header, _ = record[kind]
        got_status, body = fetch(args.server, record["url"], kind)
        if got_status != status:
            return number, record["url"], [("status", "status", status, got_status)]
        if status != 200 or kind not in (kind_header or ""):
            return number, record["url"], []
        recorded = open(f"{args.recording}/{number:03d}.{kind}", "rb").read()
        try:
            want = json.loads(recorded) if kind == "json" else xml_tree(recorded)
            got = json.loads(body) if kind == "json" else xml_tree(body)
        except Exception as error:
            return number, record["url"], [("body", "parse", None, str(error)[:80])]
        out = []
        diff(want, got, "", out, "root")
        return number, record["url"], out

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        results = list(pool.map(check, jobs))
    tally = collections.Counter()
    sample = {}
    for number, url, problems in results:
        if not args.strict:
            problems = [p for p in problems if p[1] != "extra"]
        for path, what, want, got in problems:
            key = (path if what != "status" else f"{want}->{got}", what)
            tally[key] += 1
            sample.setdefault(key, (number, url, want, got))
    exact = sum(not p for _, _, p in results)
    compatible = sum(all(what == "extra" for _, what, _, _ in p) for _, _, p in results)
    for (path, what), count in tally.most_common(args.show):
        number, url, want, got = sample[(path, what)]
        print(f"{count:5} {what:8} {path:60.60} want={str(want)[:44]!r} got={str(got)[:44]!r}  #{number} {url[:50]}")
    print(f"\n{exact}/{len(results)} answers identical ({100 * exact / max(1, len(results)):.1f}%), {sum(tally.values())} differences")
    print(f"{compatible}/{len(results)} answers have everything Plex sends ({100 * compatible / max(1, len(results)):.1f}%)")
    if args.url is None and args.show >= 40:
        print("failing:", " ".join(str(n) for n, _, p in results if any(x[1] != "extra" for x in p)))
    sys.exit(compatible != len(results))


if __name__ == "__main__":
    main()
