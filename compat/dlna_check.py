#!/usr/bin/env python3
"""Walk a throwaway SymPlex server's DLNA service the way a TV does, and check the answers against UPnP.

The server listens on 127.0.0.1 only, so nothing is announced on the network. The script generates its own small
media files and stops only the server it started.

With --discover it instead looks for a server by SSDP and waits for its farewell. That multicasts, so run it only on
an isolated network, such as a Docker network shared with a SymPlex container, and stop that container while it waits.

usage: dlna_check.py --bin server/target/debug/symplex [--port N] [--dlna-port N] [--work DIR]
       dlna_check.py --discover [--seconds N]
"""
import argparse
import http.client
import http.server
import json
import pathlib
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from xml.sax.saxutils import escape

NS = {"d": "urn:schemas-upnp-org:device-1-0", "s": "urn:schemas-upnp-org:service-1-0", "l": "urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/",
      "dc": "http://purl.org/dc/elements/1.1/", "u": "urn:schemas-upnp-org:metadata-1-0/upnp/", "c": "urn:schemas-upnp-org:control-1-0"}
DIRECTORY = "urn:schemas-upnp-org:service:ContentDirectory:1"
CONNECTIONS = "urn:schemas-upnp-org:service:ConnectionManager:1"
failures = []


def check(name, good, detail=""):
    print(("ok    " if good else "FAIL  ") + name + (f"  [{detail}]" if detail != "" else ""), flush=True)
    if not good:
        failures.append(name)
    return good


def run(args):
    out = subprocess.run([str(a) for a in args], capture_output=True, timeout=120)
    if out.returncode:
        raise SystemExit(out.stderr.decode()[-600:])
    return out.stdout


def make_media(root):
    def video(path, codec, sound, seconds=12, title=None):
        path.parent.mkdir(parents=True, exist_ok=True)
        picture = ["-c:v", "libx265", "-tag:v", "hvc1", "-x265-params", "log-level=error"] if codec == "hevc" else ["-c:v", "libx264", "-preset", "veryfast"]
        run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc=s=640x360:r=25:d={seconds}", "-f", "lavfi", "-i",
             f"sine=frequency=440:duration={seconds}", *picture, "-g", "25", "-pix_fmt", "yuv420p", "-c:a", sound, "-shortest", path])

    def song(path, number, title):
        path.parent.mkdir(parents=True, exist_ok=True)
        run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=8", "-metadata", "artist=Check & Band",
             "-metadata", "album=Check Album", "-metadata", f"title={title}", "-metadata", f"track={number}", path])

    video(root / "Movies/Alpha <&> (2001)/Alpha <&> (2001).mp4", "h264", "aac")
    video(root / "Movies/Bravo (2002)/Bravo (2002).mkv", "hevc", "ac3")
    wide = root / "Movies/Delta (2004).mkv"
    run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=3840x2160:r=25:d=2", "-vf", "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc", "-c:v",
         "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error", wide])
    for episode in (1, 2):
        video(root / f"TV/Show/Season 01/Show - S01E0{episode}.mp4", "h264", "aac", 4)
    song(root / "Music/Check & Band/Check Album/01 - First.flac", 1, "First")
    song(root / "Music/Check & Band/Check Album/02 - Second.mp3", 2, "Second")
    (root / "Photos/Trip").mkdir(parents=True, exist_ok=True)
    for name in ("one.jpg", "two.png"):
        run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=800x600:d=1", "-frames:v", "1", root / "Photos/Trip" / name])


class Server:
    def __init__(self, binary, work, port, dlna):
        self.base, self.dlna = f"http://127.0.0.1:{port}", f"http://127.0.0.1:{dlna}"
        self.args = [str(binary), "--data-dir", str(work / "data"), "--port", str(port), "--bind", "127.0.0.1", "--dlna-port", str(dlna),
                     "--transcode-dir", str(work / "transcode")]
        self.log = open(work / "server.log", "ab")
        self.process = None

    def start(self):
        self.process = subprocess.Popen(self.args, stdout=self.log, stderr=self.log)
        for _ in range(200):
            if self.process.poll() is not None:
                break
            try:
                if self.api("/identity"):
                    return
            except OSError:
                time.sleep(0.05)
        self.stop()
        raise SystemExit(f"SymPlex did not start, see {self.log.name}")

    def stop(self):
        if self.process and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(15)
            except subprocess.TimeoutExpired:
                self.process.kill()

    def api(self, path, method="GET", params=None):
        url = self.base + path + ("?" + urllib.parse.urlencode(params) if params else "")
        request = urllib.request.Request(url, method=method, headers={"Accept": "application/json", "X-Plex-Client-Identifier": "dlna-check"})
        with urllib.request.urlopen(request, timeout=30) as reply:
            body = reply.read()
            return json.loads(body).get("MediaContainer") if "json" in reply.headers.get("Content-Type", "") and body else True

    def http(self, path, method="GET", headers=None, body=None, limit=None):
        url = urllib.parse.urlparse(path if path.startswith("http") else self.dlna + path)
        connection = http.client.HTTPConnection(url.hostname, url.port, timeout=60)
        try:
            connection.request(method, url.path + (f"?{url.query}" if url.query else ""), body=body, headers=headers or {})
            reply = connection.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, reply.read(limit)
        finally:
            connection.close()

    def soap(self, service, action, **arguments):
        name = "ContentDirectory" if service == DIRECTORY else "ConnectionManager"
        inner = "".join(f"<{k}>{escape(str(v))}</{k}>" for k, v in arguments.items())
        body = (f'<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body>'
                f'<u:{action} xmlns:u="{service}">{inner}</u:{action}></s:Body></s:Envelope>')
        status, _, data = self.http(f"/{name}/control", "POST", {"SOAPACTION": f'"{service}#{action}"', "Content-Type": 'text/xml; charset="utf-8"'}, body.encode())
        document = ET.fromstring(data)
        if status != 200:
            code = document.find(".//c:errorCode", NS)
            return status, int(code.text) if code is not None else None
        answer = document.find(f".//{{{service}}}{action}Response")
        return status, {child.tag: child.text or "" for child in answer}

    def browse(self, object_id, flag="BrowseDirectChildren", start=0, count=0, sort=""):
        status, out = self.soap(DIRECTORY, "Browse", ObjectID=object_id, BrowseFlag=flag, Filter="*", StartingIndex=start, RequestedCount=count, SortCriteria=sort)
        if status != 200:
            raise AssertionError(f"browse {object_id}: {status} {out}")
        return list(ET.fromstring(out["Result"])), int(out["NumberReturned"]), int(out["TotalMatches"])


def title(node):
    return node.findtext("dc:title", "", NS)


def upnp_class(node):
    return node.findtext("u:class", "", NS)


def walk(server):
    """Every object a TV can reach, with the rules each listing has to keep."""
    seen, problems, waiting = {}, [], ["0"]
    while waiting:
        parent = waiting.pop(0)
        children, returned, total = server.browse(parent)
        if not (returned == total == len(children)):
            problems.append(f"{parent}: counts {returned}/{total} for {len(children)}")
        for node in children:
            key, container = node.get("id"), node.tag.endswith("container")
            if not key or node.get("parentID") != parent or node.get("restricted") != "1" or not title(node):
                problems.append(f"{parent}: {node.attrib} lacks a required value")
            if not upnp_class(node).startswith("object.container" if container else "object.item"):
                problems.append(f"{key}: class {upnp_class(node)}")
            own, _, _ = server.browse(key, "BrowseMetadata")
            if len(own) != 1 or own[0].get("id") != key or title(own[0]) != title(node):
                problems.append(f"{key}: BrowseMetadata differs")
            if container:
                if int(node.get("childCount", -1)) != server.browse(key)[2]:
                    problems.append(f"{key}: childCount {node.get('childCount')}")
                if key not in seen:
                    waiting.append(key)
            elif node.find("l:res", NS) is None:
                problems.append(f"{key}: nothing to play")
            seen[key] = node
    check("every listing keeps the ContentDirectory rules", not problems, problems[:5] or f"{len(seen)} objects")
    return seen


def check_description(server):
    status, headers, data = server.http("/DeviceDescription.xml")
    check("device description", status == 200 and "text/xml" in headers.get("content-type", ""), status)
    device = ET.fromstring(data).find("d:device", NS)
    needed = ["deviceType", "friendlyName", "manufacturer", "modelName", "UDN", "serviceList"]
    check("it has what UPnP requires", all(device.find(f"d:{n}", NS) is not None for n in needed) and device.findtext("d:UDN", "", NS).startswith("uuid:"))
    check("it is a MediaServer", device.findtext("d:deviceType", "", NS) == "urn:schemas-upnp-org:device:MediaServer:1")
    icons = device.findall("d:iconList/d:icon", NS)
    good = []
    for icon in icons:
        status, _, image = server.http(icon.findtext("d:url", "", NS))
        width = int(icon.findtext("d:width", "0", NS))
        if icon.findtext("d:mimetype", "", NS) == "image/png":
            good.append(status == 200 and image[1:4] == b"PNG" and int.from_bytes(image[16:20]) == width)
        else:
            good.append(status == 200 and image[:2] == b"\xff\xd8")
    check("icons in the formats and sizes of DlnaDescriptionIcons", len(icons) == 6 and all(good), len(icons))
    for service in device.findall("d:serviceList/d:service", NS):
        name = service.findtext("d:SCPDURL", "", NS)
        status, _, data = server.http(name)
        document = ET.fromstring(data)
        declared = {v.findtext("s:name", "", NS) for v in document.findall("s:serviceStateTable/s:stateVariable", NS)}
        used = {a.findtext("s:relatedStateVariable", "", NS) for a in document.findall(".//s:argument", NS)}
        check(f"{name} declares every variable it uses", status == 200 and used and used <= declared, used - declared)


def check_actions(server):
    status, info = server.soap(CONNECTIONS, "GetProtocolInfo")
    check("GetProtocolInfo lists what is served", status == 200 and "http-get:*:video/mp4:*" in info["Source"])
    check("connection ids", server.soap(CONNECTIONS, "GetCurrentConnectionIDs")[1] == {"ConnectionIDs": "0"})
    check("connection info", server.soap(CONNECTIONS, "GetCurrentConnectionInfo", ConnectionID=0)[1].get("Status") == "OK")
    check("search and sort capabilities", "dc:title" in server.soap(DIRECTORY, "GetSearchCapabilities")[1]["SearchCaps"]
          and "dc:title" in server.soap(DIRECTORY, "GetSortCapabilities")[1]["SortCaps"])
    check("unknown object is error 701", server.soap(DIRECTORY, "Browse", ObjectID="i999999", BrowseFlag="BrowseDirectChildren") == (500, 701))
    check("unknown action is error 401", server.soap(DIRECTORY, "DestroyObject", ObjectID="0") == (500, 401))
    check("bad search is error 708", server.soap(DIRECTORY, "Search", ContainerID="0", SearchCriteria='res@size > "1"') == (500, 708))
    check("garbage is answered, not crashed", server.http("/ContentDirectory/control", "POST", {"SOAPACTION": "x"}, b"\xff<<")[0] == 500)
    check("a huge request is refused", server.http("/ContentDirectory/control", "POST", {}, b"x" * 200_000)[0] == 413)


def check_listing(server, seen):
    by_title = {title(n): n for n in seen.values()}
    top, _, _ = server.browse("0")
    check("the root lists the libraries", [title(n) for n in top] == ["Movies", "TV", "Music", "Photos"], [title(n) for n in top])
    wanted = {"Alpha <&> (2001)", "Bravo (2002)", "Show", "Check & Band", "Check Album", "Trip"}
    check("films, shows, music and photos are there", wanted <= set(by_title), wanted - set(by_title))
    movies = next(n.get("id") for n in top if title(n) == "Movies")
    all_films, _, total = server.browse(movies)
    page, returned, matches = server.browse(movies, start=1, count=1)
    check("paging returns the asked part and the full total", returned == 1 and matches == total and page[0].get("id") == all_films[1].get("id"))
    # The "Recently Added" folder is not an item and keeps no place in a sort.
    backwards = [title(n) for n in server.browse(movies, sort="-dc:title")[0] if n.tag.endswith("item")]
    check("sorting by title", backwards == sorted(backwards, key=str.lower, reverse=True), backwards)
    status, found = server.soap(DIRECTORY, "Search", ContainerID="0", Filter="*", StartingIndex=0, RequestedCount=0, SortCriteria="",
                                SearchCriteria='upnp:class derivedfrom "object.item.videoItem" and dc:title contains "brav"')
    titles = [title(n) for n in ET.fromstring(found["Result"])] if status == 200 else found
    check("search finds a film by part of its title", titles == ["Bravo (2002)"], titles)
    found = server.soap(DIRECTORY, "Search", ContainerID="0", SearchCriteria='upnp:class derivedfrom "object.item.audioItem"')[1]
    check("search by class finds the songs", int(found["TotalMatches"]) == 2, found["TotalMatches"])


def probe(path):
    out = run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name:format=format_name,duration", "-of", "json", path])
    data = json.loads(out)
    return data["format"]["format_name"], sorted(s["codec_name"] for s in data["streams"]), float(data["format"].get("duration", 0))


def check_files(server, seen, media, work):
    originals = {p.stat().st_size: p for p in media.rglob("*") if p.is_file()}
    items = {title(n): n for n in seen.values() if n.tag.endswith("item")}
    direct, ranged, headers_right = [], [], []
    for node in items.values():
        for res in node.findall("l:res", NS):
            url, info = res.text, res.get("protocolInfo")
            if "/media/" not in url:
                continue
            status, headers, body = server.http(url, headers={"Range": "bytes=10-1009", "getcontentFeatures.dlna.org": "1"})
            original = originals.get(int(res.get("size")))
            ranged.append(status == 206 and original is not None and body == original.read_bytes()[10:1010]
                          and headers.get("content-range") == f"bytes 10-1009/{res.get('size')}")
            headers_right.append(headers.get("contentfeatures.dlna.org") == info.split(":", 3)[3] and headers.get("transfermode.dlna.org") in ("Streaming", "Interactive")
                                 and headers.get("content-type") == info.split(":")[2])
            status, headers, body = server.http(url, "HEAD")
            direct.append(status == 200 and headers.get("content-length") == res.get("size") and body == b"" and headers.get("accept-ranges") == "bytes")
    check("every file answers HEAD with its size", direct and all(direct), f"{sum(direct)}/{len(direct)}")
    check("byte ranges return the file's own bytes", ranged and all(ranged), f"{sum(ranged)}/{len(ranged)}")
    check("DLNA headers match the listed protocolInfo", headers_right and all(headers_right), f"{sum(headers_right)}/{len(headers_right)}")

    bravo = items["Bravo (2002)"].findall("l:res", NS)
    check("a film a player may not decode offers a converted stream first", "/convert/" in bravo[0].text and "DLNA.ORG_CI=1" in bravo[0].get("protocolInfo"))
    status, headers, body = server.http(bravo[0].text)
    out = work / "converted.ts"
    out.write_bytes(body)
    kind, codecs, length = probe(out)
    check("converted video is MPEG-TS with H.264", status == 200 and kind == "mpegts" and codecs == ["ac3", "h264"] and 10 <= length <= 14, (kind, codecs, round(length, 1)))
    status, headers, body = server.http(bravo[0].text, headers={"TimeSeekRange.dlna.org": "npt=8.0-"})
    out.write_bytes(body)
    check("a time seek starts further in", status == 200 and 3 <= probe(out)[2] <= 4.6 and headers.get("timeseekrange.dlna.org", "").startswith("npt=8.000-"),
          (round(probe(out)[2], 1), headers.get("timeseekrange.dlna.org")))
    check("seeking past the end is refused", server.http(bravo[0].text, headers={"TimeSeekRange.dlna.org": "npt=99-"})[0] == 416)
    status, headers, body = server.http(bravo[0].text, "HEAD")
    check("HEAD on a converted stream claims no length", status == 200 and "content-length" not in headers and body == b"", headers.get("content-length"))
    wide = items["Delta (2004)"].findall("l:res", NS)[0].text
    status, _, body = server.http(wide)
    out.write_bytes(body)
    seen_as = run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height,pix_fmt,color_transfer", "-of",
                   "csv=p=0", out]).decode().strip()
    check("4K HDR arrives as 1080p SDR H.264", status == 200 and "/convert/" in wide and seen_as.startswith("h264,1920,1080,yuv420p,bt709"), seen_as)
    first = items["01. First"].findall("l:res", NS)
    status, _, body = server.http(first[0].text)
    out = work / "converted.mp3"
    out.write_bytes(body)
    check("FLAC is offered as MP3 too", "/convert/" in first[0].text and status == 200 and probe(out)[1] == ["mp3"])
    check("a song carries artist, album and number", items["01. First"].findtext("u:artist", "", NS) == "Check & Band"
          and items["01. First"].findtext("u:album", "", NS) == "Check Album" and items["01. First"].findtext("u:originalTrackNumber", "", NS) == "1")
    art = next((n.findtext("u:albumArtURI", None, NS) for n in seen.values() if n.findtext("u:albumArtURI", None, NS)), None)
    if art:
        status, headers, body = server.http(art)
        check("posters are small JPEGs", status == 200 and body[:2] == b"\xff\xd8", status)
    else:
        check("posters are listed", False)
    check("a path outside the library is not served", all(server.http(p)[0] == 404 for p in ("/media/1/999999.mp4", "/media/../../etc/passwd", "/convert/x/y.ts", "/art/999999.jpg")))


class Listener:
    def __init__(self):
        received = self.received = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_NOTIFY(self):
                received.append((dict(self.headers), self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()))
                self.send_response(200)
                self.end_headers()

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/events"


def wait_for(what, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if what():
            return True
        time.sleep(0.2)
    return bool(what())


def check_events(server, media, section):
    listener = Listener()
    status, headers, _ = server.http("/ContentDirectory/event", "SUBSCRIBE", {"CALLBACK": f"<{listener.url}>", "NT": "upnp:event"})
    sid = headers.get("sid", "")
    check("subscribing to changes", status == 200 and sid.startswith("uuid:") and headers.get("timeout") == "Second-1800", status)
    check("the first event carries SystemUpdateID", wait_for(lambda: listener.received, 5) and "<SystemUpdateID>" in listener.received[0][1])
    before = int(server.soap(DIRECTORY, "GetSystemUpdateID")[1]["Id"])
    shutil.copy(media / "Movies/Bravo (2002)/Bravo (2002).mkv", media / "Movies/Charlie (2003).mkv")
    server.api(f"/library/sections/{section}/refresh")
    changed = wait_for(lambda: int(server.soap(DIRECTORY, "GetSystemUpdateID")[1]["Id"]) > before, 30)
    check("a new film raises SystemUpdateID", changed)
    check("and subscribers are told", wait_for(lambda: len(listener.received) > 1, 10), len(listener.received))
    check("renewing", server.http("/ContentDirectory/event", "SUBSCRIBE", {"SID": sid})[0] == 200)
    check("unsubscribing once", server.http("/ContentDirectory/event", "UNSUBSCRIBE", {"SID": sid})[0] == 200
          and server.http("/ContentDirectory/event", "UNSUBSCRIBE", {"SID": sid})[0] == 412)
    check("events are not sent to a third machine",
          server.http("/ContentDirectory/event", "SUBSCRIBE", {"CALLBACK": "<http://192.0.2.1/x>", "NT": "upnp:event"})[0] == 412)


def refused(server):
    try:
        server.http("/DeviceDescription.xml")
        return False
    except OSError:
        return True


def discover(seconds):
    group, target = ("239.255.255.250", 1900), "urn:schemas-upnp-org:device:MediaServer:1"
    listening = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    listening.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listening.bind(("", group[1]))
    listening.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton(group[0]) + socket.inet_aton("0.0.0.0"))
    searching = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    searching.settimeout(4)
    searching.sendto(f'M-SEARCH * HTTP/1.1\r\nHOST: {group[0]}:{group[1]}\r\nMAN: "ssdp:discover"\r\nMX: 1\r\nST: {target}\r\n\r\n'.encode(), group)

    def headers(data):
        return {k.strip().upper(): v.strip() for k, _, v in (line.partition(":") for line in data.decode().split("\r\n")[1:]) if k}

    try:
        data, _ = searching.recvfrom(4096)
    except TimeoutError:
        check("a search is answered", False)
        return
    answer = headers(data)
    check("a search is answered", data.startswith(b"HTTP/1.1 200 OK") and answer.get("ST") == target and answer.get("USN", "").endswith(target), answer.get("USN"))
    with urllib.request.urlopen(answer["LOCATION"], timeout=10) as reply:
        device = ET.fromstring(reply.read()).find("d:device", NS)
    check("its LOCATION leads to the description", device is not None and answer["USN"].startswith(device.findtext("d:UDN", "?", NS)), answer["LOCATION"])
    print("waiting for the farewell", flush=True)
    listening.settimeout(1)
    end, farewells = time.time() + seconds, set()
    while time.time() < end and len(farewells) < 5:
        try:
            message = headers(listening.recvfrom(4096)[0])
        except TimeoutError:
            continue
        if message.get("NTS") == "ssdp:byebye":
            farewells.add(message.get("NT"))
    check("a stopping server says goodbye for each of its names", len(farewells) == 5, len(farewells))


def main():
    options = argparse.ArgumentParser()
    options.add_argument("--bin")
    options.add_argument("--discover", action="store_true")
    options.add_argument("--seconds", type=int, default=60)
    options.add_argument("--port", type=int, default=32515)
    options.add_argument("--dlna-port", type=int, default=32469)
    options.add_argument("--work")
    args = options.parse_args()
    if args.discover:
        discover(args.seconds)
        raise SystemExit(1 if failures else 0)
    if not args.bin:
        options.error("--bin is required")
    work = pathlib.Path(args.work or tempfile.mkdtemp(prefix="symplex-dlna-check-")).resolve()
    for name in ("data", "media", "transcode"):
        shutil.rmtree(work / name, ignore_errors=True)
    (work / "data").mkdir(parents=True)
    media = work / "media"
    make_media(media)
    with socket.socket() as probe_port:
        if probe_port.connect_ex(("127.0.0.1", args.dlna_port)) == 0:
            raise SystemExit(f"port {args.dlna_port} is in use")
    server = Server(pathlib.Path(args.bin).resolve(), work, args.port, args.dlna_port)
    server.start()
    try:
        for kind, name in (("movie", "Movies"), ("show", "TV"), ("artist", "Music"), ("photo", "Photos")):
            server.api("/library/sections/all", "POST", {"name": name, "type": kind, "agent": "tv.plex.agents.none", "language": "en-US", "location": str(media / name)})
        sections = {d["title"]: d["key"] for d in server.api("/library/sections")["Directory"]}
        counts = {"Movies": (1, 3), "TV": (4, 2), "Music": (10, 2), "Photos": (13, 2)}
        for name, (kind, expected) in counts.items():
            path = f"/library/sections/{sections[name]}/all"
            check(f"{name} scanned", wait_for(lambda: server.api(path, params={"type": kind}).get("size") == expected, 60))
        wait_for(lambda: not server.api("/activities").get("Activity"), 60)
        check("DLNA is off until the owner switches it on", refused(server))
        server.api("/:/prefs", "PUT", {"DlnaEnabled": 1})
        check("switching it on starts it", wait_for(lambda: not refused(server), 8))
        check_description(server)
        check_actions(server)
        seen = walk(server)
        check_listing(server, seen)
        check_files(server, seen, media, work)
        check_events(server, media, sections["Movies"])
        check("a request for a web domain's name is refused", server.http("/DeviceDescription.xml", headers={"Host": "evil.example.com"})[0] == 403)
        # There is no setting for this in Plex apps, so the owner writes it into Preferences.xml while the server is stopped.
        server.stop()
        preferences = work / "data/Preferences.xml"
        preferences.write_text(preferences.read_text().replace("<Preferences ", f'<Preferences SymPlexDlnaLibraries="{sections["Music"]}" '))
        server.start()
        wait_for(lambda: not refused(server), 8)
        shared = [title(n) for n in server.browse("0")[0]]
        if check("only the chosen libraries are shared", shared == ["Music"], shared):
            film = next(n for n in seen.values() if title(n) == "Bravo (2002)")
            check("files of a library that is not shared are not served", server.http(film.find("l:res", NS).text)[0] == 404)
        server.api("/:/prefs", "PUT", {"DlnaEnabled": 0})
        check("switching it off stops it", wait_for(lambda: refused(server), 8))
    finally:
        server.stop()
    print(f"\n{len(failures)} failed" + (f": {failures}" if failures else ""))
    raise SystemExit(1 if failures else 0)


if __name__ == "__main__":
    main()
