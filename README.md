# SymPlex

An open source media server that speaks the Plex Media Server API. Point it at a copy of your Plex folder and your libraries, watch history, playlists, collections, settings and item IDs are there. Scripts and tools written for a Plex server keep talking to it.

It is one program with a modern web app built in. No account with anyone is needed.

SymPlex is not made by, connected to or endorsed by Plex, Inc. "Plex" is their trademark. No Plex code or artwork is included: the API was built from the public documentation and by watching how a server answers.

![The home screen: artwork of the film you are watching, with Continue Watching below it](docs/pictures/home.webp)

<p align="center">
  <img src="docs/pictures/light.webp" width="62%" alt="A film page in the light theme">
  <img src="docs/pictures/phones.webp" width="35%" alt="The home screen and a film page on a phone">
</p>

## Try it

```sh
docker build -f docker/Dockerfile -t symplex .

docker run -d --name symplex \
  -p 32400:32400 \
  -v /path/to/config:/config \
  -v /path/to/media:/data \
  symplex
```

Open <http://localhost:32400/web/>. Coming from Plex? Read [Moving from Plex](docs/moving-from-plex.md) first and use a **copy** of your folder.

## What it does

- Scans films, shows, music and photos, with Plex's naming rules, local pictures and NFO files
- Gets film and show details, posters and episode lists from Trakt with a free client ID. Without one, or for titles Trakt does not know, it uses TMDB (with your own key), TVmaze, Wikidata and Wikipedia. Music comes from MusicBrainz
- Plays the original file when it can, and converts it when it must: HLS and DASH, hardware encoding, HDR to SDR, burned-in subtitles
- Continue Watching, search, filters, collections, smart collections, playlists, play queues
- Live TV from an HDHomeRun tuner or an M3U list, with a guide, pause and rewind, and recording of single programmes or whole series
- Skip buttons for intros and credits, found by comparing episodes
- DLNA for televisions, off until you switch it on
- Watching from outside with no open port at home, through a [relay you or a friend runs](docs/remote.md). New, and not tried over the real internet yet
- Several people with their own history, and libraries you choose to share with each
- Webhooks in Plex's format, and two-way Trakt sync with your own Trakt client ID
- Copes with damaged files: a broken film, subtitle or guide does not take the server down
- A web app for phones and desktops, light and dark
- An app for iPhone, iPad, Apple TV, Android, Android TV, and Samsung and LG TVs, which you build yourself for now

## The app

![The page of a film on a television](docs/pictures/tv.webp)

![The home screen and the page of a film on a phone, and the same page on a tablet](docs/pictures/hand.webp)

Films and shows on phones, tablets and televisions, from one code base in [`native`](native). It also runs on Samsung and LG sets from 2020 on, though it has not been tried on a real one yet. It finds the server on your network, or takes its address. A television can be signed in without typing on it: it shows a short code, and you type that code at `/web/tv` on your phone or computer. It is not in any app store yet: [build it yourself](native/README.md).

## Speed

Both servers in Docker with 4 CPU cores each, the same library of 38,850 items, middle time of many requests:

| Request | SymPlex | Plex 1.43.6 |
| --- | --- | --- |
| Home screen rows | 1.0 ms | 3.1 ms |
| One page of a film library | 2.3 ms | 30 ms |
| Films sorted by rating | 3.7 ms | 28 ms |
| One film with all details | 4.8 ms | 582 ms |
| A search nobody made before | 5.6 ms | 17 ms |
| The same search again | 0.5 ms | 10 ms |

**Memory:** 54 MB after this test, against 66 to 72 MB for Plex, as `docker stats` shows it. Right after the start Plex uses less, 31 to 33 MB against 52 MB, because SymPlex loads the whole library first: it keeps what it sorts and searches by in memory. Summaries, cast and file details wait in a compressed scratch file in the data folder, usually 75 to 300 MB for a library of this size. The system may also cache files while memory is free, and takes that back when something else needs it. Run `compat/speed.py` to measure your own speed.

## What does not work

- **Plex's own apps** on phones, televisions and consoles. They find servers through plex.tv, which SymPlex cannot join.
- Anything plex.tv provides: remote access relay, shared friends, Discover, the free streaming channels.

[Compatibility](docs/compatibility.md) has the full list and how it is measured.

## Build it

You need Rust, [bun](https://bun.sh) and ffmpeg.

```sh
cd web && bun install && bun run build
cd ../server && cargo build --release
./target/release/symplex --data-dir /path/to/folder
```

`symplex --help` lists the options. While working on the web app, `bun run dev` serves it with live reload next to a running server.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).

The pictures show Sintel, Big Buck Bunny, Spring and Caminandes by the [Blender Foundation](https://studio.blender.org/films/), shared under Creative Commons Attribution, and a frame of Night of the Living Dead, which is in the public domain. Film details come from Trakt.
