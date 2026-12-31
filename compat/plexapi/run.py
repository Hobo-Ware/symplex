#!/usr/bin/env python3
"""Run python-plexapi's own test suite against a Plex-compatible server.

Needs a python-plexapi checkout with its development requirements installed, and a server holding the
media that the checkout's tools/plex-bootstraptest.py creates. The suite edits and deletes library data,
so point it at a throwaway copy, and
give each --mode a fresh one: what the first mode leaves behind can fail tests in the second.
"""
import argparse
import os
import subprocess
import sys
from pathlib import Path

SKIPPED_FILES = ["test_sync.py", "test_myplex.py", "test_gdm.py", "test_misc.py"]
FAKE_TOKEN = "symplex-local-test"


def run(args, mode):
    checkout = args.plexapi.resolve()
    token = args.token or (FAKE_TOKEN if mode == "auth" else "")
    paths = [str(checkout), str(Path(__file__).resolve().parent), os.environ.get("PYTHONPATH", "")]
    env = dict(
        os.environ,
        PYTHONPATH=os.pathsep.join(filter(None, paths)),
        PYTHONDONTWRITEBYTECODE="1",
        HTTPS_PROXY="http://127.0.0.1:9",
        https_proxy="http://127.0.0.1:9",
        NO_PROXY="localhost,127.0.0.1",
        no_proxy="localhost,127.0.0.1",
        PLEXAPI_CONFIG_PATH=os.devnull,
        PLEXAPI_AUTH_SERVER_BASEURL=args.url,
        PLEXAPI_AUTH_SERVER_TOKEN=token if mode == "auth" else "",
        PLEXAPI_AUTH_MYPLEX_USERNAME="",
        PLEXAPI_AUTH_MYPLEX_PASSWORD="",
        PLEXAPI_TIMEOUT="15",
    )
    command = [sys.executable, "-m", "pytest", "-p", "no:cacheprovider", "-q", "-o", "faulthandler_timeout=40", "-rfEs", "--tb=short", "tests"]
    command += [f"--junitxml={args.out.resolve() / f'{mode}.xml'}"]
    command += [f"--ignore=tests/{name}" for name in SKIPPED_FILES]
    if mode == "auth":
        command += ["-p", "local_account"]
    with open(args.out / f"{mode}.txt", "w") as log:
        subprocess.run(command, cwd=checkout, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=args.timeout)
    lines = (args.out / f"{mode}.txt").read_text().strip().splitlines()
    print(f"{mode}: {lines[-1] if lines else 'no output'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--plexapi", type=Path, required=True, help="python-plexapi checkout")
    parser.add_argument("--url", required=True, help="server to test, such as http://localhost:32400")
    parser.add_argument("--out", type=Path, required=True, help="folder for the logs and JUnit results")
    parser.add_argument("--mode", choices=["anon", "auth"], action="append", help="default: both")
    parser.add_argument("--token", help="token for the signed-in mode; an unclaimed server accepts any")
    parser.add_argument("--timeout", type=int, default=600, help="seconds allowed per mode")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    for mode in args.mode or ["anon", "auth"]:
        run(args, mode)


if __name__ == "__main__":
    main()
