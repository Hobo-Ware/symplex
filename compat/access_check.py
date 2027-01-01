"""Tries to reach what a stranger or a restricted person must not reach.

usage: access_check.py <symplex binary> <data dir with a library to copy>
"""
import http.client, json, os, re, shutil, socket, sqlite3, subprocess, sys, tempfile, time
from urllib.parse import quote

OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}


def main():
    binary, source = sys.argv[1:3]
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    failed = []

    def ask(method, path, token=None, body=None, headers=()):
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        connection.putrequest(method, path)
        connection.putheader("Accept", "application/json")
        if token:
            connection.putheader("X-Plex-Token", token)
        for name, value in headers:
            connection.putheader(name, value)
        raw = body if isinstance(body, bytes) else json.dumps(body).encode() if body is not None else b""
        connection.putheader("Content-Length", str(len(raw)))
        try:
            connection.endheaders(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass
        try:
            reply = connection.getresponse()
            data = reply.read()
        except (ConnectionError, http.client.HTTPException):
            return 0, None
        try:
            return reply.status, json.loads(data)
        except ValueError:
            return reply.status, data

    def check(name, good, detail=""):
        print("ok  " if good else "FAIL", name, "" if good else detail)
        if not good:
            failed.append(name)

    def start(data):
        server = subprocess.Popen([binary, "--data-dir", data, "--port", str(port)], env={**os.environ, **OFFLINE}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            try:
                if ask("GET", "/identity")[0] == 200:
                    return server
            except OSError:
                time.sleep(0.1)
        raise SystemExit("the server did not start")

    with tempfile.TemporaryDirectory() as data:
        for name in ("Preferences.xml", "symplex.db"):
            shutil.copy(os.path.join(source, name), data)
        if os.path.isdir(os.path.join(source, "Metadata")):
            shutil.copytree(os.path.join(source, "Metadata"), os.path.join(data, "Metadata"))
        prefs = os.path.join(data, "Preferences.xml")
        with open(prefs) as f:
            text = re.sub(r' (allowedNetworks|PlexOnlineToken)="[^"]*"', "", f.read())
        with open(prefs, "w") as f:
            f.write(text)
        server = start(data)
        try:
            outside = [("X-Forwarded-For", "192.168.1.5"), ("X-Forwarded-For", "203.0.113.9")]
            browser = ("User-Agent", "Mozilla/5.0")
            check("own network acts as owner before setup", ask("GET", "/symplex/users")[0] == 200)
            check("an address written by the visitor is not believed", ask("GET", "/symplex/users", headers=outside)[0] == 401)
            check("a proxy address with a port is read", ask("GET", "/symplex/users", headers=[("X-Forwarded-For", "203.0.113.9:51234")])[0] == 401)
            check("an unreadable proxy address is not trusted", ask("GET", "/symplex/users", headers=[("X-Forwarded-For", "unknown")])[0] == 401)
            check("strangers do not get the server's details", ask("GET", "/", headers=outside)[0] == 401)
            large = b'{"a":[' + b"{}," * 400000 + b"{}]}"
            check("a stranger cannot send a large body", ask("POST", "/symplex/sign-in", body=large, headers=outside)[0] in (0, 413))
            check("a planted picture changes nothing", ask("GET", "/:/unscrobble?identifier=com.plexapp.plugins.library&key=1", headers=[browser])[0] == 401)

            owner = ask("POST", "/symplex/setup", body={"name": "Ann", "password": "longenough"})[1]["token"]
            sections = ask("GET", "/library/sections", owner)[1]["MediaContainer"]["Directory"]
            shown = next(s for s in sections if s["type"] == "movie")
            hidden = next(s for s in sections if s["type"] == "show" and ask("GET", f"/library/sections/{s['key']}/all", owner)[1]["MediaContainer"]["size"])
            item = ask("GET", f"/library/sections/{hidden['key']}/all", owner)[1]["MediaContainer"]["Metadata"][0]
            film = ask("GET", f"/library/sections/{shown['key']}/all", owner)[1]["MediaContainer"]["Metadata"][0]
            ask("POST", "/symplex/users", owner, {"name": "Kim", "password": "kimkimkim", "sections": [int(shown["key"])]})
            kim = ask("POST", "/symplex/sign-in", body={"name": "Kim", "password": "kimkimkim"})[1]["token"]
            uri = f"server://x/com.plexapp.plugins.library/library/metadata/{film['ratingKey']}"
            private = ask("POST", f"/playlists?type=video&title=Quietplans&smart=0&uri={quote(uri)}", owner)[1]["MediaContainer"]["Metadata"][0]["ratingKey"]

            found = lambda token, query: json.dumps([h.get("Metadata", []) for h in ask("GET", f"/hubs/search?{query}", token)[1]["MediaContainer"]["Hub"]])
            word = quote(item["title"])
            check("the owner finds the hidden show", item["title"] in found(owner, f"query={word}&sectionId={hidden['key']}"))
            check("search in a hidden library finds nothing", item["title"] not in found(kim, f"query={word}&sectionId={hidden['key']}"))
            check("the owner finds their own list", "Quietplans" in found(owner, "query=quietplans"))
            check("other people's lists are not found", "Quietplans" not in found(kim, "query=quietplans"))
            for path in (f"/playlists/{private}/items", f"/library/metadata/{private}"):
                reply = ask("POST", f"/playlists?type=video&title=copy&smart=0&uri={quote('server://x/com.plexapp.plugins.library' + path)}", kim)[1]
                copied = isinstance(reply, dict) and reply["MediaContainer"].get("Metadata", [{}])[0].get("leafCount", 0)
                check(f"someone else's list cannot be copied through {path.split('/')[1]}", not copied, reply)
            for what in ("thumb", "art", "theme", "clearLogo"):
                check(f"no {what} from a hidden library", ask("GET", f"/library/metadata/{item['ratingKey']}/{what}", kim)[0] == 404)
            check("pictures of a shared library still load", ask("GET", f"/library/metadata/{film['ratingKey']}/thumb", kim)[0] == ask("GET", f"/library/metadata/{film['ratingKey']}/thumb", owner)[0])
            episode = ask("GET", f"/library/metadata/{item['ratingKey']}/allLeaves", owner)[1]["MediaContainer"]["Metadata"][0]
            part = episode["Media"][0]["Part"][0]
            hidden_key = quote(f"/library/metadata/{episode['ratingKey']}")
            thumb = quote(f"/library/metadata/{item['ratingKey']}/thumb")
            local = quote(f"http://127.0.0.1:{port}/library/metadata/{item['ratingKey']}/thumb")
            choice = f"path={hidden_key}&mediaIndex=0&partIndex=0&protocol=hls&directPlay=0&directStream=1&session=abc"
            closed = {
                "its video file": ("GET", part["key"]),
                "a resized picture of it": ("GET", f"/photo/:/transcode?width=100&height=100&url={thumb}"),
                "a resized picture by full address": ("GET", f"/photo/:/transcode?width=100&height=100&url={local}"),
                "a playback decision": ("GET", f"/video/:/transcode/universal/decision?{choice}"),
                "a conversion": ("GET", f"/video/:/transcode/universal/start.m3u8?{choice}"),
                "its subtitles": ("GET", f"/library/metadata/{episode['ratingKey']}/subtitles"),
                "its seek previews": ("GET", f"/library/parts/{part['id']}/indexes/sd"),
                "its chapter pictures": ("GET", f"/library/media/{episode['Media'][0]['id']}/chapterImages/1"),
                "a picture of the library": ("GET", f"/library/sections/{hidden['key']}/composite/1"),
                "a progress report": ("GET", f"/:/timeline?ratingKey={episode['ratingKey']}&key={hidden_key}&state=playing&time=1000&duration=9000"),
                "a stream choice": ("PUT", f"/library/parts/{part['id']}?audioStreamID=0"),
            }
            for what, (method, path) in closed.items():
                status = ask(method, path, kim)[0]
                check(f"a restricted person does not get {what}", status in (400, 403, 404), status)
            check("the owner still gets the progress report through", ask(*closed["a progress report"], owner)[0] == 200)
            film_thumb = quote(f"/library/metadata/{film['ratingKey']}/thumb")
            small = f"/photo/:/transcode?width=100&height=100&url={film_thumb}"
            check("resized pictures of a shared library load", ask("GET", small, kim)[0] == ask("GET", small, owner)[0])
            for method, path in (("GET", "/status/sessions"), ("GET", "/transcode/sessions"), ("GET", "/status/sessions/terminate?sessionId=x"), ("GET", f"/library/sections/{shown['key']}/refresh"), ("PUT", f"/library/metadata/{film['ratingKey']}/refresh"), ("PUT", f"/library/metadata/{film['ratingKey']}/match?guid=imdb://tt1"), ("POST", "/butler/BackupDatabase")):
                check(f"only an administrator may use {path.split('?')[0]}", ask(method, path, kim)[0] in (401, 403), ask(method, path, kim)[0])
            check("pictures on this network are not fetched", ask("GET", f"/photo/:/transcode?width=9&height=9&url={quote('http://192.168.0.1/a.jpg')}", owner)[0] == 404)

            with sqlite3.connect(f"file:{quote(os.path.join(data, 'symplex.db'))}?mode=ro", uri=True) as db:
                extra = db.execute("SELECT r.related_metadata_item_id FROM metadata_relations r JOIN metadata_items m ON m.id=r.metadata_item_id WHERE m.library_section_id=? AND r.related_metadata_item_id IN (SELECT id FROM metadata_items WHERE library_section_id IS NULL)", (hidden["key"],)).fetchone()
            if extra:
                check("extras follow their library", (ask("GET", f"/library/metadata/{extra[0]}", kim)[0], ask("GET", f"/library/metadata/{extra[0]}", owner)[0]) == (404, 200))
            else:
                print("skip extras: the hidden library has none")
            check("devices are for administrators", (ask("GET", "/devices", kim)[0], ask("GET", "/devices", owner)[0]) == (403, 200))

            ask("GET", f"/:/scrobble?identifier=com.plexapp.plugins.library&key={film['ratingKey']}", owner)
            mine = ask("GET", f"/library/metadata/{film['ratingKey']}/users/top", kim)
            check("viewing counts of others stay private", mine[0] == 404, mine)

            own = ask("POST", f"/playlists?type=video&title=Mine&smart=0&uri={quote(uri)}", kim)[1]["MediaContainer"]["Metadata"][0]["ratingKey"]
            ask("PUT", f"/playlists/{own}?title=Renamed&collection%5B0%5D.tag.tag=Sneaky", kim)
            check("renaming your own list works", ask("GET", f"/playlists/{own}", kim)[1]["MediaContainer"]["Metadata"][0]["title"] == "Renamed")
            check("a list edit cannot make a collection", "Sneaky" not in json.dumps(ask("GET", "/library/tags?type=2", owner)[1]))

            queue = ask("POST", f"/playQueues?type=video&uri={quote(uri)}", kim)[1]["MediaContainer"]
            people = ask("GET", "/symplex/users", owner)[1]["users"]
            person = next(u["id"] for u in people if u["name"] == "Kim")
            ask("PUT", f"/symplex/users/{person}", owner, {"sections": [int(hidden["key"])]})
            later = ask("GET", f"/playQueues/{queue['playQueueID']}", kim)[1]["MediaContainer"]
            check("an old play queue follows a new restriction", queue.get("Metadata") and not later.get("Metadata"), later)

            made = ask("POST", f"/library/collections?type=1&title=Pinned&smart=0&sectionId={shown['key']}&uri={quote(uri)}", owner)[1]["MediaContainer"]["Metadata"][0]["ratingKey"]
            manage = f"/hubs/sections/{shown['key']}/manage"
            ask("POST", f"{manage}?metadataItemId={made}&promotedToOwnHome=1", owner)
            pin = f"custom.collection.{shown['key']}.{made}"
            pinned = lambda: pin in json.dumps(ask("GET", manage, owner)[1])
            check("a collection can be pinned", pinned())
            check("a wrong move is refused", ask("PUT", f"{manage}/{pin}/move?after=nope", owner)[0] == 400)
            check("and keeps the pin", pinned())

            def linked(key):
                with sqlite3.connect(f"file:{quote(os.path.join(data, 'symplex.db'))}?mode=ro", uri=True) as db:
                    return db.execute("SELECT count(*) FROM metadata_relations WHERE metadata_item_id=?", (key,)).fetchone()[0]

            for section in sections:
                keys = [m["ratingKey"] for m in ask("GET", f"/library/sections/{section['key']}/all", owner)[1]["MediaContainer"].get("Metadata", [])]
                rich = next((k for k in keys if linked(k)), None)
                if section["type"] == "movie" and rich and len(keys) > 1:
                    other = next(k for k in keys if k != rich)
                    total = linked(rich) + linked(other)
                    ask("PUT", f"/library/metadata/{other}/merge?ids={rich}", owner)
                    end = time.time() + 5
                    while linked(other) != total and time.time() < end:
                        time.sleep(0.1)
                    check("a merge keeps the links to extras", linked(other) == total, (linked(other), total))
                    break
            else:
                print("skip merging extras: no film with extras in this library")

            photos = [s for s in sections if s["type"] == "photo"]
            albums = [m for s in photos for m in ask("GET", f"/library/sections/{s['key']}/all?type=14", owner)[1]["MediaContainer"].get("Metadata", [])]
            nested = next(((a["ratingKey"], c["ratingKey"]) for a in albums for c in ask("GET", f"/library/metadata/{a['ratingKey']}/children", owner)[1]["MediaContainer"].get("Metadata", []) if c.get("type") == "photo" and "Media" not in c), None)
            if nested:
                check("an album cannot be merged into its own child", ask("PUT", f"/library/metadata/{nested[1]}/merge?ids={nested[0]}", owner)[0] == 400)
                check("and the server is still up", ask("GET", f"/library/metadata/{nested[1]}/allLeaves", owner)[0] == 200)
            else:
                print("skip merging an album into its child: no nested albums in this library")
        finally:
            server.terminate()
            server.wait(10)

    with tempfile.TemporaryDirectory() as data:
        server = start(data)
        try:
            owner = ask("POST", "/symplex/setup", body={"name": "Ann", "password": "longenough"})[1]["token"]
            made = [ask("POST", "/symplex/users", owner, {"name": name, "password": "kimkimkim", "sections": []})[1] for name in ("Kim", "Lee")]
            people = ask("GET", "/symplex/users", owner)
            check("people added to a brand-new server get numbers of their own", people[0] == 200 and len({p["id"] for p in people[1]["users"]}) == 3, (made, people))
            signed_in = ask("POST", "/symplex/sign-in", body={"name": "Ann", "password": "longenough"})
            check("its owner can still sign in", signed_in[0] == 200, signed_in)
            kim = ask("POST", "/symplex/sign-in", body={"name": "Kim", "password": "kimkimkim"})[1]["token"]
            check("and nobody else manages it", ask("GET", "/symplex/users", owner)[0] == 200 and ask("GET", "/symplex/users", kim)[0] == 403)
        finally:
            server.terminate()
            server.wait(10)
    print(f"{len(failed)} failed")
    raise SystemExit(bool(failed))


if __name__ == "__main__":
    main()
