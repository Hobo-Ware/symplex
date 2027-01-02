"""Watching from outside through a relay: a home server on a closed Docker network, a relay, and strangers.

usage: relay_check.py [--work DIR] [--parts LIST] [--validity SECONDS] [--skip-build] [--keep]

Needs Docker and web/dist. It builds the server and the relay for Linux in a container. Both test networks
are internal, so nothing leaves this machine, and certificates come from Pebble, a stand-in for Let's Encrypt.
"""
import argparse, hashlib, http.client, json, os, random, shutil, socket, ssl, subprocess, sys, threading, time
from pathlib import Path
from urllib.parse import quote, urlencode

ROOT = Path(__file__).resolve().parent.parent
NAME = "symplex-relaycheck"
BUILDER, RUNNER = f"{NAME}-builder", f"{NAME}-run"
CARGO, TARGET = f"{NAME}-cargo", f"{NAME}-target"
HOME_NET, OUTSIDE_NET = f"{NAME}-home", f"{NAME}-outside"
PEBBLE = "ghcr.io/letsencrypt/pebble:latest"
CHALLTESTSRV = "ghcr.io/letsencrypt/pebble-challtestsrv:latest"
DNS, PEBBLE_OUT, RELAY_OUT, VIEWER = "192.168.231.2", "192.168.231.3", "192.168.231.10", "192.168.231.100"
PEBBLE_HOME, RELAY_HOME, SERVER, HOME_VIEWER = "10.231.7.3", "10.231.7.10", "10.231.7.20", "10.231.7.100"
DOMAIN, PORT = "relay.test", 32500
INVITE, PASSWORD = "a lantern in the harbour", "four calm grey herons"
FILM, SMALL = "Zebrafish Quartz Harbour", "Vermilion Pelican Orchard"



class Viewer(http.client.HTTPSConnection):
    """Reaches a name at an address of our choosing, as DNS would, from a source address of our choosing."""

    def __init__(self, host, ip, source=None, timeout=30, trust="/pki/issuer.pem"):
        context = ssl.create_default_context(cafile=trust)
        super().__init__(host, 443, context=context, timeout=timeout)
        self.ip, self.source, self.trusting = ip, source, context

    def connect(self):
        raw = socket.create_connection((self.ip, 443), self.timeout, (self.source, 0) if self.source else None)
        self.sock = self.trusting.wrap_socket(raw, server_hostname=self.host)


def connection(at, source=None, timeout=30):
    if at["host"]:
        return Viewer(at["host"], RELAY_OUT, source, timeout)
    return http.client.HTTPConnection(SERVER, PORT, timeout=timeout, source_address=(source, 0) if source else None)


def request(at, method, path, token=None, body=None, headers=None, source=None, timeout=30):
    sent = {"Accept": "application/json", "X-Plex-Client-Identifier": "relay-check", **(headers or {})}
    if token:
        sent["X-Plex-Token"] = token
    try:
        c = connection(at, source, timeout)
        c.request(method, path, body=None if body is None else json.dumps(body), headers=sent)
        reply = c.getresponse()
        data = reply.read()
        c.close()
        return {"status": reply.status, "body": data.decode(errors="replace")}
    except (OSError, http.client.HTTPException) as e:
        return {"status": 0, "body": f"{type(e).__name__}: {e}"}


def download(at, path, token, ranges=None, close=False, slowly=False):
    """The whole file, or pieces of it in the order given, each as its hash."""
    c = connection(at, timeout=60)
    hashes, total, started = [], 0, time.time()
    for piece in ranges or [None]:
        sent = {"X-Plex-Token": token, **({"Connection": "close"} if close else {})}
        if piece:
            sent["Range"] = f"bytes={piece[0]}-{piece[1]}"
        c.request("GET", path, headers=sent)
        reply = c.getresponse()
        if reply.status != (206 if piece else 200):
            return {"error": reply.status}
        digest = hashlib.sha256()
        while block := reply.read(1 << 18):
            digest.update(block)
            total += len(block)
            if slowly:
                time.sleep(0.05)
        hashes.append(digest.hexdigest())
    return {"hashes": hashes, "bytes": total, "seconds": time.time() - started}


def resume(at, path, token, size, pace, limit=400):
    """Plays a film the way a player does: after a break it asks for the rest, until it has every byte."""
    digest, got, gaps, started, last = hashlib.sha256(), 0, [], time.time(), time.time()
    while got < size and time.time() - started < limit:
        try:
            c = connection(at, timeout=8)
            c.request("GET", path, headers={"X-Plex-Token": token, "Range": f"bytes={got}-"})
            reply = c.getresponse()
            if reply.status != 206:
                raise OSError(f"status {reply.status}")
            while block := reply.read1(1 << 16):
                if time.time() - last > 3:
                    gaps.append({"from": round(last - started, 1), "to": round(time.time() - started, 1)})
                digest.update(block)
                got += len(block)
                ahead = got / pace - (time.time() - started)
                if ahead > 0:
                    time.sleep(min(ahead, 0.5))
                last = time.time()
                Path("/tmp/resumed").write_text(str(got))
        except (OSError, http.client.HTTPException):
            time.sleep(1)
    return {"bytes": got, "hash": digest.hexdigest(), "gaps": gaps, "seconds": time.time() - started}


def wait(at, limit):
    """Seconds until the server answers through the relay."""
    started = time.time()
    while time.time() - started < limit:
        if request(at, "GET", "/identity", timeout=3)["status"] == 200:
            return {"seconds": time.time() - started}
        time.sleep(0.25)
    return {"seconds": None}


def certificate(at):
    try:
        c = Viewer(at["host"], RELAY_OUT)
        c.connect()
        der = c.sock.getpeercert(True)
        until = c.sock.getpeercert()["notAfter"]
        c.close()
        return {"print": hashlib.sha256(der).hexdigest()[:16], "until": ssl.cert_time_to_seconds(until)}
    except ssl.SSLCertVerificationError as e:
        expired = e.verify_message == "certificate has expired"
        context = ssl._create_unverified_context()
        with context.wrap_socket(socket.create_connection((RELAY_OUT, 443), 10), server_hostname=at["host"]) as s:
            der = s.getpeercert(True)
        return {"print": hashlib.sha256(der).hexdigest()[:16], "until": 0, "error": "expired" if expired else str(e)}
    except OSError as e:
        return {"print": None, "error": str(e)}


def raw(send, timeout=15, source=None):
    """What the relay answers to these bytes before it closes the connection."""
    with socket.create_connection((RELAY_OUT, 443), timeout, (source, 0) if source else None) as s:
        back = b""
        try:
            s.sendall(send)
            while block := s.recv(4096):
                back += block
        except TimeoutError:
            return {"closed": False, "answer": back.hex()}
        except OSError:
            pass
        return {"closed": True, "answer": back.hex()}


def handshake_by_hand(host, send_name, chunk):
    """A real TLS client whose first message leaves one piece at a time."""
    context = ssl.create_default_context(cafile="/pki/issuer.pem")
    context.check_hostname = send_name
    incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
    tls = context.wrap_bio(incoming, outgoing, server_hostname=host if send_name else None)
    with socket.create_connection((RELAY_OUT, 443), 15) as s:
        s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        first = True

        def flush():
            nonlocal first
            data = outgoing.read()
            step = chunk if first and data else max(len(data), 1)
            for at in range(0, len(data), step):
                s.sendall(data[at:at + step])
                if first and chunk == 1:
                    time.sleep(0.002)
            first = first and not data

        def driven(action):
            while True:
                try:
                    result = action()
                    flush()
                    return result
                except ssl.SSLWantReadError:
                    flush()
                    data = s.recv(65536)
                    if not data:
                        raise OSError("closed")
                    incoming.write(data)

        try:
            driven(tls.do_handshake)
            driven(lambda: tls.write(b"GET /identity HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"))
            return {"answer": driven(lambda: tls.read(100)).decode()[:15]}
        except (OSError, ssl.SSLError) as e:
            return {"error": str(e)}


def idle(at, sources, each):
    """Holds many silent connections and, while they are held, asks the server something real."""
    held = []
    for n in range(sources):
        for _ in range(each):
            try:
                held.append(socket.create_connection((RELAY_OUT, 443), 10, (f"192.168.231.{101 + n}", 0)))
            except OSError:
                pass
    time.sleep(1)
    alive = 0
    for s in held:
        s.setblocking(False)
        try:
            alive += s.recv(1) != b""
        except BlockingIOError:
            alive += 1
        except OSError:
            pass
    during = request(at, "GET", "/identity")["status"]
    Path("/tmp/holding").write_text(str(alive))
    time.sleep(13)
    left = 0
    for s in held:
        try:
            left += s.recv(1) != b""
        except BlockingIOError:
            left += 1
        except OSError:
            pass
        s.close()
    return {"opened": len(held), "held": alive, "during": during, "left": left}


def storm(at, count):
    """Viewers who say which server they want and leave at once."""
    context = ssl.create_default_context(cafile="/pki/issuer.pem")
    outgoing = ssl.MemoryBIO()
    tls = context.wrap_bio(ssl.MemoryBIO(), outgoing, server_hostname=at["host"])
    try:
        tls.do_handshake()
    except ssl.SSLWantReadError:
        pass
    greeting, sent = outgoing.read(), 0
    for n in range(count):
        try:
            with socket.create_connection((RELAY_OUT, 443), 10, (f"192.168.231.{101 + n % 40}", 0)) as s:
                s.sendall(greeting)
                sent += 1
        except OSError:
            pass
    return {"sent": sent}


def stall(at, path, token, count, seconds):
    """Viewers who ask for a film and then read none of it."""
    held = []
    for _ in range(count):
        c = connection(at)
        c.request("GET", path, headers={"X-Plex-Token": token})
        held.append((c, c.getresponse()))
    Path("/tmp/stalled").write_text(str(len(held)))
    time.sleep(seconds)
    return {"stalled": len(held)}


INSIDE = {"request": request, "download": download, "resume": resume, "wait": wait, "certificate": certificate,
          "raw": lambda at, hex, source=None: raw(bytes.fromhex(hex), source=source),
          "handshake": lambda at, send_name=True, chunk=4096: handshake_by_hand(at["host"], send_name, chunk),
          "idle": idle, "storm": storm, "stall": stall}



def sh(*args, check=True, timeout=600, **kwargs):
    done = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=timeout, **kwargs)
    if check and done.returncode:
        raise SystemExit(f"{' '.join(str(a) for a in args[:6])} failed:\n{done.stdout[-2000:]}\n{done.stderr[-3000:]}")
    return done


def docker(*args, **kwargs):
    return sh("docker", *args, **kwargs)


class Check:
    def __init__(self, work, validity):
        self.work, self.validity, self.failed, self.passed, self.report = work, validity, [], 0, {}
        self.containers = []

    def ok(self, name, good, detail=""):
        print("ok  " if good else "FAIL", name, "" if good else detail, flush=True)
        self.passed += bool(good)
        if not good:
            self.failed.append(name)
        return good

    def note(self, name, value):
        self.report[name] = value
        print(f"      {name}: {value}", flush=True)


    def build(self):
        dist = ROOT / "web/dist/index.html"
        if not dist.exists():
            raise SystemExit("build the web app first: bun run build in web/")
        build = self.work / "build"
        build.mkdir(parents=True, exist_ok=True)
        (build / "builder.Dockerfile").write_text("FROM rust:1-alpine\nRUN apk add --no-cache build-base cmake perl openssl\n")
        (build / "run.Dockerfile").write_text("FROM alpine:3\nRUN apk add --no-cache ffmpeg python3 openssl tcpdump iproute2\n")
        docker("build", "-q", "-t", BUILDER, "-f", build / "builder.Dockerfile", build)
        docker("build", "-q", "-t", RUNNER, "-f", build / "run.Dockerfile", build)
        script = "set -e\nfor crate in relay server; do cd /src/$crate; CARGO_TARGET_DIR=/target/$crate cargo build --release; done\ncp /target/relay/release/symplex-relay /target/server/release/symplex /target/"
        jobs = os.environ.get("CARGO_BUILD_JOBS", "4")
        done = docker("run", "--rm", "--name", f"{NAME}-build", "-v", f"{ROOT}/relay:/src/relay", "-v", f"{ROOT}/server:/src/server", "-v", f"{ROOT}/web/dist:/src/web/dist",
                      "-v", f"{CARGO}:/usr/local/cargo/registry", "-v", f"{TARGET}:/target", "-e", f"CARGO_BUILD_JOBS={jobs}", BUILDER, "sh", "-c", script, timeout=2400, check=False)
        if done.returncode:
            raise SystemExit("the build failed:\n" + done.stderr[-6000:])

    def pki(self):
        pki = self.work / "pki"
        shutil.rmtree(pki, ignore_errors=True)
        pki.mkdir(parents=True)
        script = """set -e
        cd /pki
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout ca.key -out ca.pem -days 2 -subj /CN=check-ca 2>/dev/null
        openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout relay.key -out relay.csr -subj /CN=relay.test 2>/dev/null
        printf 'subjectAltName=DNS:relay.test\\nbasicConstraints=CA:FALSE\\n' > relay.ext
        openssl x509 -req -in relay.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out relay.pem -days 2 -extfile relay.ext 2>/dev/null
        chmod 644 relay.key"""
        docker("run", "--rm", "-v", f"{pki}:/pki", RUNNER, "sh", "-c", script)
        made = docker("create", PEBBLE).stdout.strip()
        docker("cp", f"{made}:/test/certs/pebble.minica.pem", pki / "minica.pem")
        docker("rm", made)
        (pki / "trust.pem").write_text((pki / "ca.pem").read_text() + (pki / "minica.pem").read_text())
        config = {"pebble": {"listenAddress": "0.0.0.0:14000", "managementListenAddress": "0.0.0.0:15000", "certificate": "test/certs/localhost/cert.pem",
                             "privateKey": "test/certs/localhost/key.pem", "httpPort": 5002, "tlsPort": 443, "ocspResponderURL": "", "externalAccountBindingRequired": False,
                             "domainBlocklist": [], "retryAfter": {"authz": 1, "order": 1}, "keyAlgorithm": "ecdsa",
                             "profiles": {"default": {"description": "short, to see a renewal", "validityPeriod": self.validity}}}}
        (pki / "pebble.json").write_text(json.dumps(config))

    def media(self):
        media = self.work / "media"
        for title, year, seconds, rate in ((FILM, 2001, 100, "24M"), (SMALL, 1999, 8, "8M")):
            folder = media / f"{title} ({year})"
            if (folder / f"{title} ({year}).mp4").exists():
                continue
            folder.mkdir(parents=True, exist_ok=True)
            docker("run", "--rm", "-v", f"{folder}:/out", RUNNER, "ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25", "-f", "lavfi", "-i", "sine=frequency=440",
                   "-t", str(seconds), "-c:v", "libx264", "-preset", "ultrafast", "-b:v", rate, "-minrate", rate, "-maxrate", rate, "-bufsize", rate,
                   "-x264-params", "nal-hrd=cbr", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-movflags", "+faststart", f"/out/{title} ({year}).mp4", timeout=900)

    def start(self, name, *args):
        docker("rm", "-f", f"{NAME}-{name}", check=False)
        docker("run", "-d", "--name", f"{NAME}-{name}", "--label", NAME, *args)
        self.containers.append(f"{NAME}-{name}")

    def join(self, name, net, ip, *aliases):
        docker("network", "connect", "--ip", ip, *[x for a in aliases for x in ("--alias", a)], net, f"{NAME}-{name}")

    def networks(self):
        self.remove()
        docker("network", "create", "--internal", "--subnet", "10.231.7.0/24", HOME_NET)
        docker("network", "create", "--internal", "--subnet", "192.168.231.0/24", OUTSIDE_NET)

    def up(self):
        pki = self.work / "pki"
        self.networks()
        self.start("dns", "--network", OUTSIDE_NET, "--ip", DNS, CHALLTESTSRV, "-defaultIPv4", RELAY_OUT, "-defaultIPv6", "",
                   "-dnsserver", ":8053", "-http01", "", "-https01", "", "-tlsalpn01", "", "-doh", "")
        self.pebble()
        self.relay()
        viewer = ["-v", f"{pki}:/pki:ro", "-v", f"{ROOT}/compat:/compat:ro", "--cap-add", "NET_ADMIN", RUNNER, "sleep", "3600"]
        self.start("viewer", "--network", OUTSIDE_NET, "--ip", VIEWER, *viewer)
        self.start("home-viewer", "--network", HOME_NET, "--ip", HOME_VIEWER, *viewer)
        add = "; ".join(f"ip addr add 192.168.231.{101 + n}/24 dev eth0" for n in range(40))
        docker("exec", f"{NAME}-viewer", "sh", "-c", add)

    def pebble(self):
        pki = self.work / "pki"
        self.start("pebble", "--network", HOME_NET, "--ip", PEBBLE_HOME, "--network-alias", "pebble", "-v", f"{pki}:/check:ro",
                   "-e", "PEBBLE_VA_NOSLEEP=1", "-e", "PEBBLE_AUTHZREUSE=0", PEBBLE, "-config", "/check/pebble.json", "-dnsserver", f"{DNS}:8053")
        self.join("pebble", OUTSIDE_NET, PEBBLE_OUT, "pebble")

    def issuer(self):
        """The root that Pebble made for this run, which viewers trust as a browser trusts Let's Encrypt."""
        fetch = "import ssl,urllib.request;print(urllib.request.urlopen('https://pebble:15000/roots/0',context=ssl.create_default_context(cafile='/pki/minica.pem')).read().decode())"
        for _ in range(50):
            done = docker("exec", f"{NAME}-viewer", "python3", "-c", fetch, check=False)
            if done.returncode == 0:
                (self.work / "pki/issuer.pem").write_text(done.stdout)
                return
            time.sleep(0.2)
        raise SystemExit("pebble did not answer")

    def relay(self, *extra):
        pki = self.work / "pki"
        self.start("relay", "--network", HOME_NET, "--ip", RELAY_HOME, "--network-alias", DOMAIN, "--ulimit", "nofile=16384", "-v", f"{pki}:/pki:ro", "-v", f"{TARGET}:/bin-check:ro",
                   "-e", f"SYMPLEX_RELAY_INVITE={INVITE}", RUNNER, "/bin-check/symplex-relay", "--domain", DOMAIN, "--cert", "/pki/relay.pem", "--key", "/pki/relay.key", *extra)
        self.join("relay", OUTSIDE_NET, RELAY_OUT, DOMAIN)

    def server(self, name="server", ip=SERVER):
        docker("volume", "rm", "-f", f"{NAME}-{name}-data", check=False)
        self.start(name, "--network", HOME_NET, "--ip", ip, "-v", f"{self.work}/pki:/pki:ro", "-v", f"{self.work}/media:/media:ro", "-v", f"{TARGET}:/bin-check:ro",
                   "-v", f"{NAME}-{name}-data:/data", "-e", "SYMPLEX_RELAY_CA=/pki/trust.pem", "-e", "RUST_LOG=info", RUNNER,
                   "/bin-check/symplex", "--data-dir", "/data", "--port", str(PORT))

    def remove(self):
        ids = docker("ps", "-aq", "--filter", f"label={NAME}").stdout.split()
        if ids:
            docker("rm", "-f", "-v", *ids)
        for net in (HOME_NET, OUTSIDE_NET):
            docker("network", "rm", net, check=False)
        for name in ("server", "unclaimed"):
            docker("volume", "rm", "-f", f"{NAME}-{name}-data", check=False)


    def inside(self, action, at=None, viewer="viewer", patience=600, **kwargs):
        done = docker("exec", f"{NAME}-{viewer}", "python3", "/compat/relay_check.py", "--inside", action, json.dumps({"at": {"host": at}, **kwargs}), timeout=patience, check=False)
        if done.returncode:
            return {"status": 0, "body": done.stderr[-800:], "error": done.stderr[-800:]}
        return json.loads(done.stdout.splitlines()[-1])

    def home(self, method, path, **kwargs):
        """Asks the server directly from the home network."""
        return self.inside("request", None, "home-viewer", method=method, path=path, **kwargs)

    def away(self, method, path, **kwargs):
        """Asks through the relay from outside."""
        return self.inside("request", self.host, method=method, path=path, **kwargs)

    def status(self):
        return json.loads(self.home("GET", "/symplex/relay", token=self.token)["body"])

    def state(self, wanted, limit=60, contains=""):
        end = time.time() + limit
        while time.time() < end:
            now = self.status()
            if now["state"] == wanted and contains in (now.get("problem") or ""):
                return now
            time.sleep(0.5)
        return now

    def set(self, **settings):
        return self.home("PUT", "/:/prefs?" + urlencode(settings), token=self.token)["status"]

    def log(self, name):
        done = docker("logs", f"{NAME}-{name}")
        return done.stdout + done.stderr

    def memory(self, name):
        """Resident memory in MB."""
        out = docker("exec", f"{NAME}-{name}", "sh", "-c", "grep -h VmRSS /proc/1/status").stdout.split()
        return round(int(out[1]) / 1024, 1)

    def claim(self):
        wait_for(lambda: self.home("GET", "/identity")["status"] == 200, 30, "the server did not start")
        made = self.home("POST", "/symplex/setup", body={"name": "Ann", "password": PASSWORD})
        self.token = json.loads(made["body"])["token"]

    def library(self):
        add = urlencode({"name": "Films", "type": "movie", "agent": "tv.plex.agents.none", "scanner": "Plex Movie", "language": "en-US", "location": "/media"})
        made = self.home("POST", f"/library/sections?{add}", token=self.token)
        if made["status"] != 201:
            raise SystemExit(f"no library: {made}")
        section = json.loads(made["body"])["MediaContainer"]["Directory"][0]["key"]
        self.section = section

        def films():
            listed = json.loads(self.home("GET", f"/library/sections/{section}/all", token=self.token)["body"])["MediaContainer"].get("Metadata", [])
            return {f["title"].split(" (")[0]: f for f in listed if f.get("Media", [{}])[0].get("duration")}

        wait_for(lambda: len(films()) == 2, 90, "the scan did not finish")
        found = films()
        part = lambda title: found[title]["Media"][0]["Part"][0]
        self.film, self.film_size = part(FILM)["key"], part(FILM)["size"]
        self.small = part(SMALL)["key"]


def wait_for(probe, limit, why):
    end = time.time() + limit
    while time.time() < end:
        if probe():
            return
        time.sleep(0.5)
    raise SystemExit(why)


def basics(c):
    status = c.home("GET", "/symplex/relay", token=c.token)
    c.ok("off by default", json.loads(status["body"]) == {"state": "off", "problem": None, "address": None}, status)
    c.ok("nothing is registered while off", "is connected" not in c.log("relay"))
    c.note("server memory with the feature off, idle (MB)", c.memory("server"))
    c.set(SymPlexAcmeDirectory="https://pebble:14000/dir", SymPlexRelayAddress=f"https://{DOMAIN}/", SymPlexRelayInvite="not the word", SymPlexRelayEnabled="1")
    now = c.state("problem", contains="invite")
    c.ok("a wrong invite word is refused and the reason is shown", "does not know your invite word" in (now.get("problem") or ""), now)
    began = time.time()
    c.set(SymPlexRelayInvite=INVITE)
    now = c.state("ready", 60)
    if not c.ok("with the invite word it becomes ready", now["state"] == "ready", now):
        print(c.log("server")[-3000:], c.log("relay")[-2000:], c.log("pebble")[-3000:])
        raise SystemExit("not ready")
    c.note("seconds from switching on to ready, with a certificate", round(time.time() - began, 1))
    time.sleep(3)
    c.note("server memory with the feature on, idle (MB)", c.memory("server"))
    c.note("relay memory with one server, idle (MB)", c.memory("relay"))
    c.host = now["address"].removeprefix("https://")
    c.ok("the address is a name under the relay", c.host.endswith("." + DOMAIN) and len(c.host.split(".")[0]) == 26, c.host)
    prefs = c.home("GET", "/:/prefs", token=c.token)["body"]
    c.ok("the invite word is never sent back", INVITE not in prefs)
    modes = docker("exec", f"{NAME}-server", "sh", "-c", "cd /data && stat -c '%a %n' Relay Relay/*").stdout
    c.ok("keys and certificate are readable by the server's user only", all(line.split()[0] == ("700" if line.split()[1] == "Relay" else "600") for line in modes.splitlines()) and ".pem" in modes, modes)
    c.ok("a viewer outside reaches the server with a checked certificate", c.away("GET", "/identity")["status"] == 200)
    c.ok("the web app is served through the relay", "<html" in c.away("GET", "/web/")["body"].lower())
    signed = c.away("POST", "/symplex/sign-in", body={"name": "Ann", "password": PASSWORD})
    c.ok("the owner signs in from outside", signed["status"] == 200, signed)


def playing(c):
    path = f"{c.film}?X-Plex-Token={c.token}"
    direct = c.inside("download", None, "home-viewer", path=path, token=c.token)
    through = c.inside("download", c.host, path=path, token=c.token)
    source = next((c.work / "media").glob(f"{FILM}*/*.mp4"))
    original = hashlib.sha256(source.read_bytes()).hexdigest()
    c.ok("the whole film arrives through the relay, byte for byte", through.get("hashes") == [original] == direct.get("hashes"), (direct, through))
    rate = lambda d: round(d["bytes"] * 8 / d["seconds"] / 1e6)
    c.note("film size (MB)", round(c.film_size / 1e6))
    c.note("speed direct, plain HTTP (Mbit/s)", rate(direct))
    c.note("speed through the relay, TLS end to end (Mbit/s)", rate(through))
    size = c.film_size
    spots = random.Random(7).sample(range(0, size - 2_000_000), 20)
    jumps = [[s, s + random.Random(s).randrange(1, 1_500_000)] for s in spots] + [[size - 100_000, size - 1], [0, 0]]
    got = c.inside("download", c.host, path=path, token=c.token, ranges=jumps)
    data = source.read_bytes()
    c.ok("22 jumps through the film give the same bytes", got.get("hashes") == [hashlib.sha256(data[a:b + 1]).hexdigest() for a, b in jumps], got)
    end = 12_000_000
    got = c.inside("download", c.host, path=path, token=c.token, ranges=[[0, end - 1]], close=True, slowly=True)
    c.ok("an answer the server closes after arrives whole, even at a slow reader", got.get("hashes") == [hashlib.sha256(source.read_bytes()[:end]).hexdigest()], got)
    docker("exec", f"{NAME}-viewer", "sh", "-c", f"echo '{RELAY_OUT} {c.host}' >> /etc/hosts")
    for at in ("0", "60", "7"):
        played = docker("exec", f"{NAME}-viewer", "ffmpeg", "-v", "error", "-tls_verify", "1", "-ca_file", "/pki/issuer.pem", "-ss", at, "-i", f"https://{c.host}{path}",
                        "-t", "100" if at == "0" else "3", "-f", "null", "-", check=False)
        c.ok(f"ffmpeg plays the film through the relay from second {at} without errors", played.returncode == 0 and not played.stderr.strip(), played.stderr[-500:])
    events = docker("exec", f"{NAME}-viewer", "python3", "-c",
                    "import sys;sys.path.insert(0,'/compat');from relay_check import *;"
                    f"v=Viewer('{c.host}','{RELAY_OUT}',timeout=20);v.request('GET','/:/eventsource/notifications?X-Plex-Token={c.token}');r=v.getresponse();print(r.status,r.getheader('content-type'))", check=False)
    c.ok("live notifications stream through the relay", events.stdout.startswith("200 text/event-stream"), events.stdout + events.stderr[-500:])

    docker("exec", "-d", f"{NAME}-viewer", "python3", "/compat/relay_check.py", "--inside", "resume",
           json.dumps({"at": {"host": c.host}, "path": path, "token": c.token, "size": 80_000_000, "pace": 8e6}))
    wait_for(lambda: docker("exec", f"{NAME}-viewer", "sh", "-c", "test -s /tmp/resumed", check=False).returncode == 0, 20, "no playback")
    time.sleep(3)
    c.note("server memory with the feature on, during a film (MB)", c.memory("server"))
    c.note("relay memory during a film (MB)", c.memory("relay"))
    time.sleep(10)


def who_may_in(c):
    c.set(allowedNetworks="192.168.231.0/24,10.231.7.0/24")
    c.ok("at home an allowed network needs no sign-in", c.home("GET", "/library/sections")["status"] == 200)
    c.ok("through the relay the same rule lets nobody in", c.away("GET", "/library/sections")["status"] == 401)
    for claimed in ("127.0.0.1", "192.168.1.5", "192.168.231.100"):
        got = c.away("GET", "/library/sections", headers={"X-Forwarded-For": claimed})
        c.ok(f"a viewer who claims to be {claimed} is refused", got["status"] == 401, got)
    for path in ("/", "/:/prefs", "/symplex/users", "/clients", "/status/sessions", "/symplex/relay", c.film):
        got = c.away("GET", path)
        c.ok(f"a stranger outside cannot reach {path.split('/file')[0][:40]}", got["status"] in (401, 403), got["status"])
    got = c.away("POST", "/symplex/pair", body={"name": "TV"})
    c.ok("a sign-in code cannot be asked for from outside", got["status"] == 403, got)
    got = c.home("POST", "/symplex/pair", body={"name": "TV"})
    c.ok("at home a sign-in code still can", got["status"] == 201, got)
    got = c.away("POST", "/symplex/setup", body={"name": "Eve", "password": "eveeveeve"})
    c.ok("the owner cannot be set up from outside", got["status"] == 403, got)
    c.set(allowedNetworks="")
    seen = c.log("server")
    c.set(logDebug="1")
    c.away("GET", "/identity")
    c.ok("the log names the viewer's address and says it came through the relay", f"for {VIEWER} through the relay" in c.log("server")[len(seen):])
    c.set(logDebug="0")


def capture(c):
    """Records everything on the relay's two sides while a viewer signs in, browses and plays."""
    captures = c.work / "captures"
    captures.mkdir(exist_ok=True)

    def record(name, of, action):
        docker("rm", "-f", f"{NAME}-tcpdump", check=False)
        c.start("tcpdump", "--network", f"container:{NAME}-{of}", "--cap-add", "NET_ADMIN", "--cap-add", "NET_RAW", "-v", f"{captures}:/cap", RUNNER,
                "tcpdump", "-i", "any", "-U", "-s", "0", "-Z", "root", "-w", f"/cap/{name}.pcap")
        time.sleep(1.5)
        action()
        time.sleep(1.5)
        docker("stop", "-t", "3", f"{NAME}-tcpdump")
        return (captures / f"{name}.pcap").read_bytes()

    def browse(viewer, host):
        def run():
            signed = c.inside("request", host, viewer, method="POST", path="/symplex/sign-in", body={"name": "Ann", "password": PASSWORD})
            token = json.loads(signed["body"])["token"]
            run.token = token
            listed = c.inside("request", host, viewer, method="GET", path=f"/library/sections/{c.section}/all", token=token)
            assert SMALL in listed["body"], listed
            c.inside("request", host, viewer, method="GET", path=f"/hubs/search?query={quote(SMALL)}&X-Plex-Token={token}")
            run.film = c.inside("download", host, viewer, path=f"{c.small}?X-Plex-Token={token}", token=token)
        return run

    wanted = lambda token: {"title": SMALL.split()[0].encode(), "second title": FILM.split()[0].encode(), "token": token.encode(), "password": PASSWORD.encode(),
                            "header name": b"X-Plex-Token"}
    plain = browse("home-viewer", None)
    control = record("control-direct-plain-http", "server", plain)
    found = [k for k, v in wanted(plain.token).items() if v in control]
    c.ok("the search finds title, token and password in a plain HTTP capture", len(found) == 5, found)
    outside = browse("viewer", c.host)
    seen = record("relay-both-sides", "relay", outside)
    found = [k for k, v in wanted(outside.token).items() if v in seen]
    c.ok("a capture on both sides of the relay holds no title, token or password", not found, found)
    c.ok("that capture did record the traffic", c.host.encode() in seen and len(seen) > 2 * outside.film["bytes"], len(seen))
    c.ok("nor does it hold the invite word", INVITE.encode() not in seen)
    c.note("bytes captured on the relay", len(seen))
    for name in ("server", "relay"):
        log = c.log(name)
        c.ok(f"the {name} log holds no password, token or invite word", not [s for s in (PASSWORD, outside.token, c.token, INVITE) if s in log])


def greetings(c):
    got = c.inside("raw", hex=b"GET /identity HTTP/1.1\r\nHost: x\r\n\r\n".hex())
    c.ok("plain HTTP is closed without an answer", got == {"closed": True, "answer": ""}, got)
    got = c.inside("raw", hex=os.urandom(3000).hex())
    c.ok("rubbish is closed", got["closed"] and not got["answer"], got)
    got = c.inside("raw", hex=(b"\x16\x03\x01\xff\xff" + os.urandom(40000)).hex())
    c.ok("an endless greeting is closed", got["closed"] and not got["answer"], got)
    got = c.inside("handshake", c.host, chunk=1)
    c.ok("a greeting that arrives one byte at a time works", got.get("answer") == "HTTP/1.1 200 OK", got)
    got = c.inside("handshake", c.host, send_name=False)
    c.ok("a greeting with no name is turned away", "error" in got, got)
    before = c.memory("relay")
    server_before = c.memory("server")
    held = c.inside("idle", c.host, sources=40, each=50, patience=120)
    c.ok("2,000 silent connections are taken and the server still answers", held.get("held", 0) >= 1990 and held["during"] == 200, held)
    c.ok("they are closed after the greeting time", held.get("left", 1) == 0, held)
    docker("exec", f"{NAME}-viewer", "rm", "-f", "/tmp/holding")
    docker("exec", "-d", f"{NAME}-viewer", "python3", "/compat/relay_check.py", "--inside", "idle", json.dumps({"at": {"host": c.host}, "sources": 40, "each": 50}))
    wait_for(lambda: docker("exec", f"{NAME}-viewer", "sh", "-c", "test -e /tmp/holding", check=False).returncode == 0, 30, "no idle connections")
    c.note("relay memory before and with 2,000 silent connections (MB)", (before, c.memory("relay")))
    c.note("server memory meanwhile (MB)", (server_before, c.memory("server")))
    time.sleep(14)
    held = c.inside("idle", c.host, sources=1, each=200, patience=120)
    c.ok("one address may hold only its share", held.get("held", 999) <= 64, held)
    sent = c.inside("storm", c.host, count=3000, patience=200)
    c.note("viewers who came and left at once", sent.get("sent"))
    time.sleep(2)
    c.ok("after them the shared connection is still the same one", c.status()["state"] == "ready" and "connection to the relay was lost" not in c.log("server"), c.log("server")[-1500:])
    c.ok("and viewers get in", c.away("GET", "/identity")["status"] == 200)


def slow_readers(c):
    before = (c.memory("relay"), c.memory("server"))
    docker("exec", "-d", f"{NAME}-viewer", "python3", "/compat/relay_check.py", "--inside", "stall",
           json.dumps({"at": {"host": c.host}, "path": c.film, "token": c.token, "count": 60, "seconds": 25}))
    wait_for(lambda: docker("exec", f"{NAME}-viewer", "sh", "-c", "test -e /tmp/stalled", check=False).returncode == 0, 60, "nothing stalled")
    time.sleep(8)
    during = (c.memory("relay"), c.memory("server"))
    c.note("relay memory before and with 60 viewers who read nothing (MB)", (before[0], during[0]))
    c.note("server memory before and with them (MB)", (before[1], during[1]))
    c.ok("slow readers do not fill memory", during[0] - before[0] < 80 and during[1] - before[1] < 120, (before, during))
    got = c.inside("download", c.host, path=c.film, token=c.token, ranges=[[0, 20_000_000]])
    c.ok("others are not held up by them", got.get("bytes") == 20_000_001 and got["seconds"] < 15, got)
    time.sleep(18)


def guessing(c):
    wrong = lambda **kw: c.away("POST", "/symplex/sign-in", body={"name": "Ann", "password": "wrong-password"}, **kw)["status"]
    codes = [wrong() for _ in range(12)]
    c.ok("from one address outside, guesses stop after ten", codes == [401] * 10 + [429] * 2, codes)
    codes = [wrong(source=f"192.168.231.{101 + n}", headers={"X-Forwarded-For": f"10.0.0.{n}"}) for n in range(14)]
    c.ok("from many addresses, guesses at one account stop too", codes.count(401) <= 10 and codes[-1] == 429, codes)
    got = c.away("POST", "/symplex/sign-in", body={"name": "Ann", "password": PASSWORD}, source="192.168.231.130")
    c.ok("meanwhile even the right password waits outside", got["status"] == 429, got)
    got = c.home("POST", "/symplex/sign-in", body={"name": "Ann", "password": PASSWORD})
    c.ok("and the owner at home still gets in", got["status"] == 200, got)
    c.ok("signed-in devices outside keep working", c.away("GET", "/library/sections", token=c.token)["status"] == 200)


def recovery(c):
    path, size = f"{c.film}", c.film_size
    original = hashlib.sha256(next((c.work / "media").glob(f"{FILM}*/*.mp4")).read_bytes()).hexdigest()

    for name in ("relay", "server"):
        docker("kill", f"{NAME}-{name}")
        time.sleep(2)
        c.ok(f"with the {name} killed nobody gets in", c.away("GET", "/identity", timeout=5)["status"] == 0)
        began = time.time()
        docker("start", f"{NAME}-{name}")
        got = c.inside("wait", c.host, limit=90)
        c.ok(f"after the {name} is started again, viewers get in by themselves", got.get("seconds") is not None, got)
        c.note(f"seconds from {name} start to reachable, at most", round(time.time() - began, 1))

    result = {}
    player = threading.Thread(target=lambda: result.update(c.inside("resume", c.host, path=path, token=c.token, size=size, pace=6e6, patience=420)))
    player.start()
    time.sleep(12)
    docker("network", "disconnect", HOME_NET, f"{NAME}-server")
    cut = time.time()
    time.sleep(35)
    seen = c.log("relay")
    c.ok("the relay notices the dead link within about 30 s", "is gone: it stopped answering" in seen, seen[-800:])
    time.sleep(max(0, 60 - (time.time() - cut)))
    docker("network", "connect", "--ip", SERVER, HOME_NET, f"{NAME}-server")
    back = time.time()
    got = c.inside("wait", c.host, limit=90)
    restored = round(time.time() - back, 1)
    c.ok("the server says it noticed too", "stopped answering" in c.log("server") or "was lost" in c.log("server"))
    player.join(420)
    came_back = round(time.time() - back, 1)
    c.ok("the film that was cut for 60 s plays to the end, byte for byte", result.get("hash") == original and result.get("bytes") == size, {k: result.get(k) for k in ("bytes", "gaps", "error")})
    c.note("seconds from the network's return to reachable, at most", restored)
    c.note("seconds from the network's return to the end of the film", came_back)
    c.note("pauses in that film, as seconds from its start", result.get("gaps"))

    watched = {}
    player = threading.Thread(target=lambda: watched.update(c.inside("resume", c.host, path=path, token=c.token, size=size, pace=2e6, limit=12, patience=60)))
    player.start()
    time.sleep(4)
    c.set(SymPlexRelayEnabled="0")
    now = c.state("off", 10)
    player.join(60)
    c.ok("switching off cuts a film that is playing", 0 < watched.get("bytes", 0) < size / 2, watched.get("bytes"))
    time.sleep(1)
    got = c.away("GET", "/identity", timeout=5)
    c.ok("switched off, nobody gets in", now["state"] == "off" and got["status"] == 0, (now, got))
    c.set(SymPlexRelayEnabled="1")
    got = c.inside("wait", c.host, limit=30)
    c.ok("switched on again, the same address works at once", got.get("seconds") is not None and c.state("ready", 10)["address"] == f"https://{c.host}", got)


def renewal(c):
    first = c.inside("certificate", c.host)
    c.note("certificate fingerprint at first", first.get("print"))
    due = first["until"] - c.validity / 3
    wait_for(lambda: c.inside("certificate", c.host).get("print") not in (first["print"], None), max(30, due - time.time() + 60), "the certificate was not renewed")
    second = c.inside("certificate", c.host)
    c.ok("the certificate is renewed before it runs out, with no restart", second["print"] != first["print"] and time.time() < first["until"] and not second.get("error"), (first, second))
    docker("stop", "-t", "1", f"{NAME}-pebble")
    due = second["until"] - c.validity / 3
    now = c.state("ready", max(30, due - time.time() + 60), contains="could not be renewed")
    c.ok("a renewal that fails is reported", "could not be renewed" in (now.get("problem") or "") and now["state"] == "ready", now)
    third = c.inside("certificate", c.host)
    c.ok("and the old certificate stays in use", third["print"] == second["print"], (second, third))


def unclaimed(c):
    c.server("unclaimed", "10.231.7.30")

    def ask(method, path, body=None):
        code = ("import sys,json;sys.path.insert(0,'/compat');import relay_check as r,http.client;"
                f"h=http.client.HTTPConnection('10.231.7.30',{PORT},timeout=10);h.request({method!r},{path!r},body={json.dumps(body) if body else None!r},headers={{'Accept':'application/json'}});"
                "x=h.getresponse();print(x.status);print(x.read().decode())")
        done = docker("exec", f"{NAME}-home-viewer", "python3", "-c", code, check=False)
        status, _, text = done.stdout.partition("\n")
        return int(status or 0), text

    wait_for(lambda: ask("GET", "/identity")[0] == 200, 30, "the unclaimed server did not start")
    ask("PUT", "/:/prefs?" + urlencode({"SymPlexAcmeDirectory": "https://pebble:14000/dir", "SymPlexRelayAddress": DOMAIN, "SymPlexRelayInvite": INVITE, "SymPlexRelayEnabled": "1"}))
    time.sleep(6)
    status = json.loads(ask("GET", "/symplex/relay")[1])
    c.ok("a server with no owner refuses to start watching from outside", status["state"] == "problem" and "owner" in status["problem"] and status["address"] is None, status)
    c.ok("and never calls the relay", "10.231.7.30" not in c.log("relay"))
    docker("rm", "-f", f"{NAME}-unclaimed")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--work", type=Path, default=ROOT / "dev-data/relay-check", help="folder for media, captures and logs")
    parser.add_argument("--keep", action="store_true", help="leave the containers running")
    parser.add_argument("--skip-build", action="store_true", help="use the programs the last run built")
    every = (playing, who_may_in, capture, greetings, slow_readers, guessing, recovery, renewal, unclaimed)
    parser.add_argument("--parts", default=",".join(p.__name__ for p in every), help="parts to run after the basics, by name")
    parser.add_argument("--validity", type=int, default=240, help="seconds a test certificate holds; it is renewed with a third left")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    chosen = [p for p in every if p.__name__ in args.parts.split(",")]
    c = Check(work, args.validity)
    try:
        if not args.skip_build:
            c.build()
        c.pki()
        c.media()
        c.up()
        c.issuer()
        c.server()
        c.claim()
        c.library()
        for part in (basics, *chosen):
            print(f"-- {part.__name__}", flush=True)
            part(c)
    finally:
        logs = work / "logs"
        logs.mkdir(exist_ok=True)
        for name in c.containers:
            done = docker("logs", name, check=False)
            (logs / f"{name}.log").write_text(done.stdout + done.stderr)
        (work / f"report-{args.parts.replace(',', '-')[:60]}.json").write_text(json.dumps(c.report, indent=1))
        if not args.keep:
            c.remove()
    print(f"{c.passed} passed, {len(c.failed)} failed")
    raise SystemExit(bool(c.failed))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inside"]:
        arguments = json.loads(sys.argv[3])
        at = arguments.pop("at")
        print(json.dumps(INSIDE[sys.argv[2]](at, **arguments)))
    else:
        main()
