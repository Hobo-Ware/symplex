"""Changes settings on a running server and checks that each one does what it says.

usage: settings_check.py <symplex binary> <data dir with a library to copy>

Needs openssl and curl.
"""
import json, os, re, shutil, socket, subprocess, sys, tempfile, time
from urllib.parse import urlencode

OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}
LONG_NAME = "x" * 20000


def certificate(folder, name, days):
    key, crt, p12 = (os.path.join(folder, f"{name}.{end}") for end in ("key", "crt", "p12"))
    quiet = {"check": True, "stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", crt, "-days", str(days),
                    "-subj", f"/CN={name}", "-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1"], **quiet)
    subprocess.run(["openssl", "pkcs12", "-export", "-inkey", key, "-in", crt, "-out", p12, "-passout", "pass:secret"], **quiet)
    return crt, p12


def main():
    binary, source = sys.argv[1:3]
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    failed = []

    def check(name, good, detail=""):
        print("ok  " if good else "FAIL", name, "" if good else detail)
        if not good:
            failed.append(name)

    def curl(path, *options, scheme="http"):
        done = subprocess.run(["curl", "-sS", "-m", "20", "--noproxy", "*", "-H", "Accept: application/json", "-w", "\n%{http_code} %{http_version}",
                               *options, f"{scheme}://localhost:{port}{path}"], capture_output=True, text=True)
        body, _, end = done.stdout.rpartition("\n")
        return (end.split() or ["0", "0"]), body

    def ask(path, *options):
        (code, _), body = curl(path, *options)
        try:
            return int(code), json.loads(body)
        except ValueError:
            return int(code), body

    def put(**settings):
        return ask("/:/prefs?" + urlencode(settings), "-X", "PUT")[0]

    with tempfile.TemporaryDirectory() as data, tempfile.TemporaryDirectory() as other:
        for name in ("Preferences.xml", "symplex.db"):
            shutil.copy(os.path.join(source, name), data)
        prefs = os.path.join(data, "Preferences.xml")
        with open(prefs) as f:
            text = re.sub(r' (allowedNetworks|PlexOnlineToken|logDebug|LogVerbose|customCertificate\w+)="[^"]*"', "", f.read())
        with open(prefs, "w") as f:
            f.write(text)
        server = subprocess.Popen([binary, "--data-dir", data, "--port", str(port)], env={**os.environ, **OFFLINE}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if ask("/identity")[0] == 200:
                    break
                time.sleep(0.1)

            old, p12 = certificate(other, "first", 30)
            check("no HTTPS without a certificate", curl("/identity", "-k", scheme="https")[0][0] == "000")
            check("a certificate with the wrong password is refused quietly", put(customCertificatePath=p12, customCertificateKey="wrong") == 200)
            check("and HTTP still works", ask("/identity")[0] == 200)
            check("and HTTPS does not", curl("/identity", "-k", scheme="https")[0][0] == "000")
            put(customCertificateKey="secret")
            check("HTTPS works at once with the right password", curl("/identity", "--cacert", old, scheme="https")[0] == ["200", "1.1"])
            check("HTTP still works on the same port", ask("/identity")[0] == 200)
            address = "/library/sections/2/all?type=4&year>=2000"
            secure, plain = curl(address, "--cacert", old, "--globoff", scheme="https"), curl(address, "--globoff")
            check("a long answer to an address with odd characters is the same as over HTTP", secure == plain and len(plain[1]) > 50000, (secure[0], len(secure[1]), len(plain[1])))
            check("large requests arrive whole", curl("/identity", "--cacert", old, "-X", "POST", "-d", LONG_NAME * 50, scheme="https")[0][0] in ("200", "404"))
            idle = [socket.create_connection(("127.0.0.1", port)) for _ in range(100)]
            check("silent connections do not hold others up", curl("/identity", "--cacert", old, scheme="https")[0][0] == "200" and ask("/identity")[0] == 200)
            [s.close() for s in idle]
            new, renewed = certificate(other, "second", 60)
            os.replace(renewed, p12)
            os.utime(p12, (time.time() + 5, time.time() + 5))
            check("a renewed certificate is used without a restart", curl("/identity", "--cacert", new, scheme="https")[0][0] == "200" and curl("/identity", "--cacert", old, scheme="https")[0][0] == "000")
            with open(p12, "wb") as f:
                f.write(b"half a file")
            os.utime(p12, (time.time() + 9, time.time() + 9))
            check("a damaged renewal keeps the working one", curl("/identity", "--cacert", new, scheme="https")[0][0] == "200")
            put(customCertificatePath="")
            check("removing it switches HTTPS off", curl("/identity", "-k", scheme="https")[0][0] == "000")

            log = os.path.join(data, "Logs", "SymPlex.log")
            said = lambda path: (ask(path), time.sleep(0.2), path in open(log).read())[2]
            check("requests are logged in detail", said("/library/sections/901"))
            put(logDebug=0)
            check("and are not once that is off", not said("/library/sections/902"))
            put(LogVerbose=1)
            check("and are again when everything is logged", said("/library/sections/903"))
            put(LogVerbose=0, logDebug=1)
            ask("/library/sections/904?X-Plex-Token=do-not-log-me")
            check("no token ends up in the log", "do-not-log-me" not in open(log).read())

            put(ButlerDatabaseBackupPath=other)
            ask("/butler/BackupDatabase", "-X", "POST")
            wait = time.time() + 20
            while time.time() < wait and not any(n.startswith("com.plexapp") or n.startswith("symplex") for n in os.listdir(other)):
                time.sleep(0.2)
            check("backups go to the chosen folder", any(n.startswith("com.plexapp") or n.startswith("symplex") for n in os.listdir(other)), os.listdir(other))

            _, seasons = ask("/library/metadata/6/children")
            first = [e["ratingKey"] for e in ask("/library/metadata/7/children")[1]["MediaContainer"]["Metadata"]]
            for key in first:
                ask(f"/:/scrobble?identifier=com.plexapp.plugins.library&key={key}")
            deck = lambda: [i["ratingKey"] for i in ask("/library/onDeck")[1]["MediaContainer"].get("Metadata", [])]
            check("a new season is offered after the one before", "19" in deck(), deck())
            put(OnDeckIncludePremieres=0)
            check("and is not when that is off", "19" not in deck(), deck())
            ask("/:/scrobble?identifier=com.plexapp.plugins.library&key=19")
            check("a season that was started still is", "20" in deck(), deck())

            owner = ask("/symplex/setup", "-X", "POST", "-H", "Content-Type: application/json", "-d", json.dumps({"name": "Owner", "password": "long enough"}))
            token = lambda a: a[1].get("token") if isinstance(a[1], dict) else None
            boss = ["-H", f"X-Plex-Token: {token(owner)}"]
            ask("/symplex/users", "-X", "POST", *boss, "-H", "Content-Type: application/json", "-d", json.dumps({"name": "Guest", "password": "long enough too", "admin": False, "sections": None}))
            guest = ["-H", "X-Plex-Token: " + str(token(ask("/symplex/sign-in", "-X", "POST", "-H", "Content-Type: application/json", "-d", json.dumps({"name": "Guest", "password": "long enough too"}))))]
            places = lambda who: ('"file"' in curl("/library/metadata/8", *who)[1], '"path"' in curl("/library/sections", *who)[1])
            check("the owner sees where files are", places(boss) == (True, True), places(boss))
            check("others do not", ask("/library/metadata/8", *guest)[0] == 200 and places(guest) == (False, False), places(guest))
            ask("/:/prefs?LocationVisibility=2", "-X", "PUT", *boss)
            check("unless the owner allows it", places(guest) == (True, True), places(guest))
        finally:
            server.terminate()
            server.wait()
    print(len(failed), "failed")
    sys.exit(bool(failed))


main()
