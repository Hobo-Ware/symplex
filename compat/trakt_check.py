"""Runs SymPlex against a stand-in Trakt server and checks connecting, syncing and retrying.

usage: trakt_check.py <symplex binary> <data dir with a Plex library to copy>
"""
import http.server, json, os, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.request

OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}

calls, state = [], {"polls": 0, "down": False, "refreshed": 0}


class Trakt(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, status, body=None):
        raw = json.dumps(body).encode() if body is not None else b""
        self.send_response(status)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        self.handle_call(None)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        self.handle_call(raw if self.path == "/hook" else json.loads(raw or b"null"))

    def handle_call(self, body):
        calls.append((self.command, self.path, body, dict(self.headers)))
        tokens = {"access_token": f"access-{state['refreshed']}", "refresh_token": "again", "expires_in": state.get("lifetime", 86400), "created_at": int(time.time())}
        if self.path.startswith("/oauth/device/code"):
            return self.answer(200, {"device_code": "d", "user_code": "ABCD1234", "verification_url": "https://trakt.tv/activate", "expires_in": 600, "interval": 1})
        if self.path == "/oauth/device/token":
            state["polls"] += 1
            return self.answer(200, tokens) if state["polls"] > 1 else self.answer(400)
        if self.path == "/oauth/token":
            state["refreshed"] += 1
            tokens["access_token"] = f"access-{state['refreshed']}"
            tokens["expires_in"] = 86400
            return self.answer(200, tokens)
        if self.path == "/oauth/revoke":
            return self.answer(200, {})
        if self.path == "/hook":
            return self.answer(200)
        if state["down"]:
            self.send_response(503)
            self.send_header("Retry-After", "1")
            self.send_header("Content-Length", "0")
            return self.end_headers()
        if self.headers.get("Authorization") != f"Bearer access-{state['refreshed']}":
            return self.answer(401)
        replies = {
            "/users/settings": {"user": {"username": "tester"}},
            "/sync/last_activities": {"movies": {"watched_at": "2026-01-02T00:00:00.000Z", "rated_at": "2026-01-02T00:00:00.000Z"}, "episodes": {"watched_at": "2026-01-02T00:00:00.000Z"}},
            "/sync/watched/movies": state["movies"],
            "/sync/watched/shows": state["shows"],
            "/sync/ratings/movies": state["ratings"],
            "/sync/ratings/shows": [],
            "/sync/ratings/episodes": [],
        }
        self.answer(201 if self.command == "POST" else 200, replies.get(self.path, {}))


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def main():
    binary, source = sys.argv[1:3]
    trakt_port, port = free_port(), free_port()
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", trakt_port), Trakt).serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{port}"
    failed = []

    def ask(method, path):
        request = urllib.request.Request(base + path, method=method, headers={"Accept": "application/json"})
        with urllib.request.urlopen(request, timeout=20) as reply:
            raw = reply.read()
            return json.loads(raw) if raw[:1] == b"{" else raw

    def check(name, good, detail=""):
        print("ok  " if good else "FAIL", name, "" if good else detail)
        if not good:
            failed.append(name)

    def until(test, seconds=15):
        end = time.time() + seconds
        while time.time() < end:
            if test():
                return True
            time.sleep(0.1)
        return False

    with tempfile.TemporaryDirectory() as data:
        for name in ("Preferences.xml", "symplex.db"):
            shutil.copy(os.path.join(source, name), data)
        env = {**os.environ, **OFFLINE, "SYMPLEX_TRAKT_URL": f"http://127.0.0.1:{trakt_port}"}
        server = subprocess.Popen([binary, "--data-dir", data, "--port", str(port)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            def up():
                try:
                    return ask("GET", "/identity")
                except OSError:
                    return False

            check("server starts", until(up))
            sections = ask("GET", "/library/sections")["MediaContainer"]["Directory"]
            films = [m for s in sections if s["type"] == "movie" for m in ask("GET", f"/library/sections/{s['key']}/all?includeGuids=1")["MediaContainer"].get("Metadata", []) if any("tmdb://" in g["id"] for g in m.get("Guid", []))]
            shows = [m for s in sections if s["type"] == "show" for m in ask("GET", f"/library/sections/{s['key']}/all?includeGuids=1")["MediaContainer"].get("Metadata", []) if any("tvdb://" in g["id"] for g in m.get("Guid", []))]
            number = lambda m, kind: int(next(g["id"] for g in m["Guid"] if g["id"].startswith(kind)).split("//")[1])
            film, rated, show = films[0], films[1], shows[0]
            state["movies"] = [{"last_watched_at": "2025-05-05T10:00:00.000Z", "movie": {"ids": {"tmdb": number(film, "tmdb")}}}]
            state["ratings"] = [{"type": "movie", "rating": 9, "rated_at": "2025-05-05T10:00:00.000Z", "movie": {"ids": {"tmdb": number(rated, "tmdb")}}}]
            state["shows"] = [{"show": {"ids": {"tvdb": number(show, "tvdb")}}, "seasons": [{"number": 1, "episodes": [{"number": 1, "last_watched_at": "2025-05-05T10:00:00.000Z"}]}]}]

            check("not set up at first", ask("GET", "/symplex/trakt")["configured"] is False)
            ask("PUT", "/:/prefs?SymPlexTraktClientId=client&SymPlexTraktClientSecret=hidden-value")
            check("the secret is not shown", b"hidden-value" not in json.dumps(ask("GET", "/:/prefs")).encode())
            check("a code is shown", ask("POST", "/symplex/trakt/connect")["code"] == "ABCD1234")
            check("connects after the yes", until(lambda: ask("GET", "/symplex/trakt")["connected"]))
            check("first sync ends", until(lambda: ask("GET", "/symplex/trakt")["syncedAt"]), ask("GET", "/symplex/trakt"))
            item = lambda key: ask("GET", f"/library/metadata/{key}")["MediaContainer"]["Metadata"][0]
            check("a film watched on Trakt is watched here", item(film["ratingKey"]).get("viewCount") == 1)
            check("a rating from Trakt arrives", item(rated["ratingKey"]).get("userRating") == 9)
            check("an episode watched on Trakt is watched here", item(show["ratingKey"]).get("viewedLeafCount") == 1, item(show["ratingKey"]).get("viewedLeafCount"))
            check("requests carry the needed headers", all(h.get("trakt-api-version") == "2" and h.get("trakt-api-key") == "client" for _, where, _, h in calls if where != "/hook"))

            posts = lambda path: [body for how, where, body, _ in calls if (how, where) == ("POST", path)]
            ids = lambda body: [m["ids"].get("tmdb") for m in body.get("movies", [])]
            key = lambda m: f"key={m['ratingKey']}&identifier=com.plexapp.plugins.library"
            before = len(posts("/sync/history"))
            ask("PUT", f"/:/prefs?SymPlexWebhooks=http://127.0.0.1:{trakt_port}/hook")
            ask("GET", f"/:/scrobble?{key(rated)}")
            check("marking watched reaches Trakt", until(lambda: any(number(rated, "tmdb") in ids(b) for b in posts("/sync/history")[before:])), posts("/sync/history"))
            ask("GET", f"/:/unscrobble?{key(rated)}")
            check("marking unwatched reaches Trakt", until(lambda: any(number(rated, "tmdb") in ids(b) for b in posts("/sync/history/remove"))))
            ask("PUT", f"/:/rate?{key(film)}&rating=7")
            check("a new rating reaches Trakt", until(lambda: any(m["rating"] == 7 for b in posts("/sync/ratings") for m in b.get("movies", []))))
            check("a webhook tells about the rating", until(lambda: any(b"media.rate" in b for b in posts("/hook"))))

            def play(state, seconds):
                minutes = film["duration"]
                ask("GET", f"/:/timeline?ratingKey={film['ratingKey']}&key={film['key']}&state={state}&time={int(minutes * seconds)}&duration={minutes}&X-Plex-Client-Identifier=tv&X-Plex-Device-Name=Sofa")

            sent = lambda action: posts(f"/scrobble/{action}")
            for step, part in (("playing", 0.1), ("playing", 0.2), ("paused", 0.3), ("playing", 0.3), ("playing", 0.95), ("stopped", 0.95)):
                play(step, part)
                time.sleep(0.3)
            check("playing, pausing and stopping reach Trakt once each", until(lambda: (len(sent("start")), len(sent("pause")), len(sent("stop"))) == (2, 1, 1)), [w for _, w, _, _ in calls if "scrobble" in w])
            check("stopping near the end says how far", sent("stop") and 90 < sent("stop")[-1]["progress"] <= 100, sent("stop"))
            hooks = lambda name: sum(name in b for b in posts("/hook"))
            check("webhooks hear play, pause, resume, stop and scrobble", until(lambda: [hooks(b"media." + n) for n in (b"play", b"pause", b"resume", b"stop", b"scrobble")] == [1, 1, 1, 1, 1]), [hooks(b"media." + n) for n in (b"play", b"pause", b"resume", b"stop", b"scrobble")])

            state["down"] = True
            check("a failure is explained", ask("POST", "/symplex/trakt/sync")["problem"] is not None)
            state["down"] = False
            check("and clears again", ask("POST", "/symplex/trakt/sync")["problem"] is None)
            ask("DELETE", "/symplex/trakt")
            check("disconnects and revokes", not ask("GET", "/symplex/trakt")["connected"] and calls[-1][1] == "/oauth/revoke")

            state.update(polls=0, lifetime=10)
            ask("POST", "/symplex/trakt/connect")
            check("an old sign-in is renewed", until(lambda: state["refreshed"] > 0 and ask("GET", "/symplex/trakt")["syncedAt"]), state)

            def signed(method, path, token=None, body=None):
                headers = {"Accept": "application/json", **({"X-Plex-Token": token} if token else {})}
                request = urllib.request.Request(base + path, json.dumps(body).encode() if body else None, headers, method=method)
                with urllib.request.urlopen(request, timeout=20) as reply:
                    return json.loads(reply.read() or b"null")

            owner = signed("POST", "/symplex/setup", body={"name": "Ann", "password": "longenough"})["token"]
            person = signed("POST", "/symplex/users", owner, {"name": "Kim", "password": "kimkimkim"})["id"]
            kim = signed("POST", "/symplex/sign-in", body={"name": "Kim", "password": "kimkimkim"})["token"]
            state["polls"] = 0
            signed("POST", "/symplex/trakt/connect", kim)
            check("a second person connects", until(lambda: signed("GET", "/symplex/trakt", kim)["connected"]))
            revoked = sum(where == "/oauth/revoke" for _, where, _, _ in calls)
            signed("DELETE", f"/symplex/users/{person}", owner)
            check("removing them revokes their Trakt access", until(lambda: sum(where == "/oauth/revoke" for _, where, _, _ in calls) == revoked + 1))

            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
                udp.settimeout(3)
                udp.sendto(b"M-SEARCH * HTTP/1.1\r\n\r\n", ("127.0.0.1", 32414))
                try:
                    answer = udp.recv(1500).decode()
                except TimeoutError:
                    answer = ""
            check("answers network discovery", "Content-Type: plex/media-server" in answer, answer)
        finally:
            server.terminate()
            server.wait(10)
    print(f"{len(failed)} failed")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
