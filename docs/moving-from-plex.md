# Moving from Plex

SymPlex reads the folder Plex calls "Plex Media Server". It holds `Preferences.xml`, the library database and the pictures.

## Before you start

**Work on a copy.** SymPlex never writes to Plex's database: it imports it once into its own `symplex.db`. It does write to `Preferences.xml` and adds pictures to the folder. With a copy you can always go back.

If `Preferences.xml` is empty or damaged, SymPlex does not start and says so in the log. Starting without it would drop the owner and open the server to everyone on your network. Put a good copy back, or remove the file to begin with fresh settings.

1. Stop Plex, so the database is complete.
2. Copy the folder. In the official Docker image it is `/config/Library/Application Support/Plex Media Server`.
3. Mount the copy the same way you did for Plex, and your media under the **same paths** as before.
4. Start SymPlex. The log says `imported ... rows from the Plex library`.

## Docker

The image uses the same `/config`, `/data` and `/transcode` folders as `plexinc/pms-docker`, and the same `PLEX_UID` and `PLEX_GID`. In most compose files only the `image:` line changes. `PLEX_CLAIM` is ignored.

## Ports and access from outside

SymPlex listens on port 32400, the same as Plex. A port forward on your router, a reverse proxy or a firewall rule made for Plex keeps working.

With no open port, people outside can come in through a [relay](remote.md).

Both servers cannot use the port at once, so stop Plex first. To try SymPlex next to a running Plex, give it another port with `--port 32500` or `SYMPLEX_PORT=32500`.

## The first owner

If the server had been claimed with a Plex account, SymPlex asks for a setup code before anyone can become its owner. The code is in the log:

```sh
docker logs symplex 2>&1 | grep "Setup code"
```

You then choose a name and a password. Other people on the server get their own under Settings, People.

## Media in another place

If the files moved, tell SymPlex where they are now instead of scanning everything again:

```sh
symplex --data-dir /path/to/copy --path-map /data=/mnt/media
```

## What comes along

Libraries, titles and your edits, pictures, watch state and history, ratings, playlists, collections, markers for intros and credits, stream choices, settings, and every item ID.

Your own HTTPS certificate keeps working when its file is at the same path. In Docker, share its folder with the container too.

The import runs once. What you watch in Plex afterwards does not appear in SymPlex.
