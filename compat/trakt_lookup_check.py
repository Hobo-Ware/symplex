"""Builds a small library against a stand-in Trakt server and checks what the lookup brings back.

usage: trakt_lookup_check.py <symplex binary>
"""
import http.server, json, os, socket, subprocess, sys, tempfile, threading, time, urllib.parse, urllib.request

OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}

calls, state = [], {"port": 0}


def picture(name, width, height):
    size = f"color=c=teal:s={width}x{height}"
    return subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", size, "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"], capture_output=True, check=True).stdout


def shown(kind, size, name):
    return [f"http://127.0.0.1:{state['port']}/images/{kind}/{size}/{name}.png"]


def film():
    return {"title": "Dark City", "year": 1998, "ids": {"trakt": 11, "slug": "dark-city-1998", "imdb": "tt0118929", "tmdb": 2666}, "released": "1998-02-27", "country": "us",
            "overview": "A man wakes up.", "tagline": "They built the city.", "certification": "R", "rating": 7.61, "genres": ["science-fiction", "mystery"], "original_title": "Dark City",
            "images": {"poster": shown("posters", "thumb", "city"), "fanart": shown("fanarts", "medium", "city"), "logo": [], "clearart": [], "banner": [], "thumb": []}}


def show():
    return {"title": "Dark", "year": 2017, "ids": {"trakt": 22, "slug": "dark", "imdb": "tt5753856", "tmdb": 70523, "tvdb": 334824}, "first_aired": "2017-12-01T08:00:00.000Z", "country": "de",
            "overview": "A child goes missing.", "network": "Netflix", "certification": "TV-MA", "rating": 8.5, "genres": ["drama"], "original_title": "Dark",
            "images": {"poster": shown("posters", "thumb", "dark"), "fanart": shown("fanarts", "medium", "dark"), "logo": [], "clearart": [], "banner": [], "thumb": []}}


def episodes(translate):
    one = lambda n, title, own: {"season": 1, "number": n, "title": title, "overview": f"Part {n}.", "first_aired": f"2017-12-0{n}T08:00:00.000Z", "rating": 8.1, "ids": {"trakt": 100 + n},
                                 "images": {"screenshot": shown("episodes", "medium", f"e{n}")}, **({"translations": [{"language": "de", "country": "de", "title": own, "overview": ""}]} if translate else {})}
    return [one(1, "Secrets", "Geheimnisse"), one(2, "Lies", "Lügen")]


class Trakt(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, status, body, kind="application/json"):
        raw = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        query = dict(urllib.parse.parse_qsl(url.query))
        calls.append((url.path, query, dict(self.headers)))
        if url.path.startswith("/images/"):
            wide = "posters" not in url.path
            return self.answer(200, picture(url.path, 1280 if wide else 600, 720 if wide else 900), "image/png")
        if self.headers.get("trakt-api-key") != "client" or self.headers.get("trakt-api-version") != "2":
            return self.answer(403, {})
        people = {"cast": [{"character": "Lead", "characters": ["Lead"], "person": {"name": "Some Person", "ids": {}}, "images": {"headshot": ["media.trakt.tv/images/people/1/headshots/thumb/a.jpg.webp"]}}],
                  "crew": {"directing": [{"job": "Director", "jobs": ["Director"], "person": {"name": "Alex Proyas"}}]}}
        words = query.get("query", "").replace("\\", "").lower()
        replies = {
            "/search/movie": [{"type": "movie", "score": 1, "movie": film()}] if "dark city" in words else [],
            "/search/show": [{"type": "show", "score": 1, "show": show()}] if words == "dark" else [],
            "/search/tmdb/2666": [{"type": "movie", "movie": film()}],
            "/movies/11": film(), "/movies/11/people": people, "/movies/11/studios": [{"name": "New Line Cinema"}],
            "/movies/11/translations": [{"language": "de", "country": "de", "title": "Dark City (DE)", "overview": "Ein Mann erwacht.", "tagline": ""}],
            "/shows/22": show(), "/shows/22/people": people, "/shows/22/translations": [],
            "/shows/22/seasons": [{"number": 1, "title": "Season 1", "overview": "The start.", "ids": {}, "images": {"poster": shown("posters", "thumb", "s1")}, "episodes": episodes(False)}],
            "/shows/22/seasons/1": episodes(query.get("translations") == "de"),
            "/countries/movies": [{"name": "United States", "code": "us"}], "/countries/shows": [{"name": "Germany", "code": "de"}],
        }
        found = replies.get(url.path)
        self.answer(200, found) if found is not None else self.answer(404 if not url.path.startswith("/search") else 200, [])


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def main():
    binary, failed = sys.argv[1], []
    state["port"], port = free_port(), free_port()
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", state["port"]), Trakt).serve_forever, daemon=True).start()

    def ask(method, path):
        request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", method=method, headers={"Accept": "application/json"})
        with urllib.request.urlopen(request, timeout=30) as reply:
            raw = reply.read()
            return json.loads(raw) if raw[:1] == b"{" else raw

    def check(name, good, detail=""):
        print("ok  " if good else "FAIL", name, "" if good else detail)
        if not good:
            failed.append(name)

    def until(test, seconds=60):
        end = time.time() + seconds
        while time.time() < end:
            try:
                if found := test():
                    return found
            except (OSError, KeyError, IndexError):
                pass
            time.sleep(0.2)
        return None

    with tempfile.TemporaryDirectory() as root:
        data, films, shows = (os.path.join(root, n) for n in ("data", "films", "shows"))
        for place in (data, f"{films}/Dark City (1998)", f"{shows}/Dark/Season 01"):
            os.makedirs(place)
        clip = f"{films}/Dark City (1998)/Dark City (1998).mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=red:s=320x180:d=2", clip], check=True)
        for n in (1, 2):
            with open(clip, "rb") as source, open(f"{shows}/Dark/Season 01/Dark - S01E0{n}.mp4", "wb") as copy:
                copy.write(source.read())
        env = {**os.environ, **OFFLINE, "SYMPLEX_TRAKT_URL": f"http://127.0.0.1:{state['port']}"}
        server = subprocess.Popen([binary, "--data-dir", data, "--port", str(port)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            check("server starts", bool(until(lambda: ask("GET", "/identity"))))
            ask("PUT", "/:/prefs?SymPlexTraktClientId=client")

            def add(name, kind, language, folder):
                scanner, agent = ("Plex Movie", "tv.plex.agents.movie") if kind == "movie" else ("Plex TV Series", "tv.plex.agents.series")
                query = urllib.parse.urlencode({"name": name, "type": kind, "agent": agent, "scanner": scanner, "language": language, "location": folder})
                before = {s["key"] for s in ask("GET", "/library/sections")["MediaContainer"].get("Directory", [])}
                ask("POST", f"/library/sections?{query}")
                return next(s["key"] for s in ask("GET", "/library/sections")["MediaContainer"]["Directory"] if s["key"] not in before)

            def first(section, field="summary"):
                found = ask("GET", f"/library/sections/{section}/all")["MediaContainer"]["Metadata"][0]
                return ask("GET", f"/library/metadata/{found['ratingKey']}?includeGuids=1")["MediaContainer"]["Metadata"][0] if found.get(field) else None

            english = add("Films", "movie", "en-US", films)
            m = until(lambda: first(english)) or {}
            facts = tuple(m.get(k) for k in ("title", "year", "summary", "tagline", "contentRating", "studio", "audienceRating", "originallyAvailableAt"))
            check("film facts come from Trakt", facts == ("Dark City", 1998, "A man wakes up.", "They built the city.", "R", "New Line Cinema", 7.6, "1998-02-27"), facts)
            check("genres and country are written out", ([g["tag"] for g in m.get("Genre", [])], [c["tag"] for c in m.get("Country", [])]) == (["Science Fiction", "Mystery"], ["United States"]), (m.get("Genre"), m.get("Country")))
            check("every ID is kept", {"trakt://11", "tmdb://2666", "imdb://tt0118929"} <= {g["id"] for g in m.get("Guid", [])}, m.get("Guid"))
            check("the larger poster is fetched", any("/posters/medium/city" in path for path, _, _ in calls))
            check("the full backdrop is asked for", any("/fanarts/full/city" in path for path, _, _ in calls))
            face = (m.get("Role") or [{}])[0].get("thumb", "")
            check("cast photos go through this server", face.startswith("/photo/:/transcode?") and "media.trakt.tv" in urllib.parse.unquote(face), face)
            check("the poster can be opened", len(ask("GET", m["thumb"])) > 500)

            series = add("Shows", "show", "en-US", shows)
            s = until(lambda: first(series)) or {}
            titles = lambda key: [e["title"] for e in ask("GET", f"/library/metadata/{key}/allLeaves")["MediaContainer"]["Metadata"]]
            check("show facts come from Trakt", (s.get("title"), s.get("studio"), s.get("contentRating")) == ("Dark", "Netflix", "TV-MA"), s.get("title"))
            check("episode titles are in English", until(lambda: titles(s["ratingKey"]) == ["Secrets", "Lies"], 20), titles(s["ratingKey"]))
            check("an English show needs no request per season", not any(path == "/shows/22/seasons/1" for path, _, _ in calls))

            german = add("Serien", "show", "de-DE", shows)
            g = until(lambda: first(german)) or {}
            check("a German library gets German titles", until(lambda: titles(g["ratingKey"]) == ["Geheimnisse", "Lügen"], 20), titles(g["ratingKey"]))

            ask("PUT", f"/library/metadata/{m['ratingKey']}/unmatch")
            found = ask("GET", f"/library/metadata/{m['ratingKey']}/matches?manual=1&title=Dark%20City&year=1998")["MediaContainer"].get("SearchResult", [])
            check("Fix match offers the Trakt result", any(r["guid"] == "trakt://11" and r["score"] == 100 for r in found), found[:2])

            before = len(calls)
            ask("PUT", "/:/prefs?SymPlexTraktClientId=wrong")
            ask("GET", f"/library/metadata/{m['ratingKey']}/matches?manual=1&title=Nothing%20Like%20This&year=1950")
            check("a refused client ID is asked once per question", 1 <= len(calls) - before <= 2, len(calls) - before)
        finally:
            server.terminate()
            server.wait()
    print(len(failed), "failed")
    sys.exit(bool(failed))


main()
