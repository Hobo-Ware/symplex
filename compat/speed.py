"""Times the same requests on two servers.

usage: speed.py <name=url> <name=url> [--runs 40] [--parallel 16]
"""
import argparse, concurrent.futures, http.client, json, statistics, time, urllib.parse

CASES = [
    ("Home rows", "/hubs"),
    ("Film library, first page", "/library/sections/5/all?type=1&X-Plex-Container-Start=0&X-Plex-Container-Size=100"),
    ("Film library, page 80", "/library/sections/5/all?type=1&X-Plex-Container-Start=8000&X-Plex-Container-Size=100"),
    ("Films by rating", "/library/sections/5/all?type=1&sort=rating:desc&X-Plex-Container-Start=0&X-Plex-Container-Size=100"),
    ("Films by genre and year", "/library/sections/5/all?type=1&genre=27&year%3E=2000&sort=addedAt:desc&X-Plex-Container-Start=0&X-Plex-Container-Size=100"),
    ("Episodes, first page", "/library/sections/6/all?type=4&X-Plex-Container-Start=0&X-Plex-Container-Size=100"),
    ("One film, all details", "/library/metadata/94?includeExtras=1&includeRelated=1&includeReviews=1&includeChapters=1"),
    ("Search", "/hubs/search?query=blade&limit=10"),
    ("Library rows", "/hubs/sections/5"),
]


def ask(connection, path):
    started = time.perf_counter()
    connection.request("GET", path, headers={"Accept": "application/json"})
    reply = connection.getresponse()
    body = reply.read()
    if reply.status != 200:
        raise SystemExit(f"{path} answered {reply.status}")
    return (time.perf_counter() - started) * 1000, body


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("servers", nargs=2)
    ap.add_argument("--runs", type=int, default=40)
    ap.add_argument("--parallel", type=int, default=16)
    args = ap.parse_args()
    servers = [s.split("=", 1) for s in args.servers]
    connect = lambda url: http.client.HTTPConnection(urllib.parse.urlsplit(url).netloc, timeout=120)
    print(f"{'request':28}" + "".join(f"{n + ' ms':>14}{'slowest':>10}{'items':>7}" for n, _ in servers) + f"{'times':>9}")
    for name, path in CASES:
        row, middles = f"{name:28}", []
        for _, url in servers:
            connection = connect(url)
            times = [ask(connection, path)[0]]
            budget = time.time() + 6
            while len(times) < args.runs and time.time() < budget:
                spent, body = ask(connection, path)
                times.append(spent)
            box = json.loads(ask(connection, path)[1])["MediaContainer"]
            middles.append(statistics.median(times))
            row += f"{middles[-1]:14.2f}{max(times):10.1f}{box.get('totalSize', box.get('size', 0)):>7}"
        print(row + f"{middles[1] / middles[0]:8.1f}x")
    path = CASES[1][1]
    for name, url in servers:
        def worker(_):
            connection, done, end = connect(url), 0, time.time() + 4
            while time.time() < end:
                ask(connection, path)
                done += 1
            return done
        with concurrent.futures.ThreadPoolExecutor(args.parallel) as pool:
            total = sum(pool.map(worker, range(args.parallel)))
        print(f"{name}: {total / 4:.0f} film pages per second with {args.parallel} people at once")


if __name__ == "__main__":
    main()
