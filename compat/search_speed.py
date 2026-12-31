"""Times searches that were not asked before, the way typing makes them.

usage: search_speed.py <name=url> [<name=url> ...]
"""
import http.client, statistics, sys, time, urllib.parse

WORDS = ["blade runner", "severance", "the last", "gosling", "alien", "matrix", "breaking", "dark", "nolan", "comedy", "coco", "winter", "stranger"]

for name, url in (s.split("=", 1) for s in sys.argv[1:]):
    connection = http.client.HTTPConnection(urllib.parse.urlsplit(url).netloc, timeout=60)
    times = []
    for word in WORDS:
        for end in range(2, len(word) + 1):
            query = urllib.parse.quote(word[:end])
            started = time.perf_counter()
            connection.request("GET", f"/hubs/search?query={query}&limit=10", headers={"Accept": "application/json"})
            connection.getresponse().read()
            times.append((time.perf_counter() - started) * 1000)
    times.sort()
    print(f"{name}: middle {statistics.median(times):.1f} ms, 95% under {times[int(len(times) * 0.95)]:.1f} ms, slowest {times[-1]:.1f} ms, {len(times)} searches")
