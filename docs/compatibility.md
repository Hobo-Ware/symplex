# Compatibility

The goal is that a program written for a Plex server cannot tell the difference. This is how close it is and where it is not.

## How it is measured

- **Recorded answers.** 414 requests were sent to Plex 1.43.6 and the answers kept. `compat/compare.py` sends the same requests to SymPlex and compares every field. 332 of 414 answers contain everything Plex sends. 296 are identical.
- **python-plexapi.** The test suite of the most used Plex library runs against both servers with `compat/plexapi/run.py`.
- **Behaviour.** `scan_check.py`, `play_check.py`, `access_check.py`, `settings_check.py`, `marker_check.py`, `tv_check.py`, `dlna_check.py`, `trakt_check.py` and `trakt_lookup_check.py` cover scanning, playback, permissions, settings, intros and credits, live TV and recording, DLNA, sync and Trakt lookups.
- **Damage.** `torture_check.py` feeds a server cut, scrambled and hostile files, broken streams, a full disk, killed helpers and bad clients, and checks that it stays up, answers quickly and never claims success for something that failed.

Most of the remaining differences are about the machine (paths, platform, time zone), the order of similar titles, or lists that Plex fills from its own online services.

## Different on purpose

| Subject | SymPlex |
| --- | --- |
| Signing in | Local accounts. Tokens from plex.tv are not accepted. A television can show a short code that someone who is signed in types at `/web/tv` |
| Requests from other websites | Refused unless they carry a token |
| Plex Pass | Paid features are not advertised. What SymPlex can do is on for everyone |
| Matching | IDs come from open sources, so new items do not get `plex://` IDs. Imported ones keep theirs |

## Not available

- Plex's own apps, which need plex.tv to find a server
- Plex's own remote access relay ([SymPlex has its own](remote.md)), Discover, Watchlist, Plex's streaming channels
- Live TV: Plex's own guide, DASH for live channels, skipping ads, deleting old recordings by itself, replacing a recording with a better one, and taking over tuners already set up in Plex. Add the tuner again in SymPlex
- DLNA: subtitles, the second and later parts of films split over several files, and the Xbox 360
- Loudness analysis and sonic analysis for music
- Film posters larger than about 250 pixels, and English episode titles for some foreign shows, unless you add a Trakt client ID or a TMDB key in Settings

## Plex settings without an effect

SymPlex keeps these and gives them back, but does nothing with them. The web app does not show them.

- Trailers and videos before a film, and the folder with music videos
- Smart shuffle and loudness analysis
- Address versions, preferred network and refusing old encryption (TLS 1.0 and 1.1 are always refused)
- Folder for prepared downloads, background conversion speed and count
- When to make chapter pictures: they are made when someone asks for them

## Live TV and recording

Works with HDHomeRun tuners and with channel lists (M3U, over HTTP, RTSP or UDP). The guide has to be in XMLTV format, as a link or a file, and may be compressed. Set both up under Settings, Live TV.

- The last 30 minutes of a channel can be rewound.
- When every tuner is busy and a recording is due, the recording takes the tuner of someone who is watching.
- Recordings go to your film and show libraries, named so that the scanner finds them.

## DLNA

Off until you switch it on under Settings, Network. DLNA has no sign-in: everyone on your network can then see and play what it shares. That is every library, unless you list libraries in `SymPlexDlnaLibraries`. It uses port 32469 (`--dlna-port` changes it) and finds televisions with multicast, which does not pass Docker's default network. In Docker, run the container with `--network host`.

## HTTPS

Plex gets its certificate from plex.tv, which SymPlex cannot do. Your own certificate works as in Plex: a PKCS #12 file under Settings, Network. HTTP and HTTPS then share one port, and a renewed file is picked up without a restart. Programs that only accept Plex's own `plex.direct` addresses cannot connect.

## Settings SymPlex adds

They live in `Preferences.xml` next to Plex's own and are all optional.

| Name | Use |
| --- | --- |
| `SymPlexTmdbToken` | Your TMDB API key or read access token, asked after Trakt |
| `SymPlexTraktClientId` | Client ID of your Trakt app: turns on Trakt for details and pictures, and lets people connect their accounts |
| `SymPlexTraktClientSecret` | Only for older Trakt apps that have a secret |
| `SymPlexDlnaLibraries` | Numbers or names of the libraries DLNA shares, with commas between them. Empty means all |
| `SymPlexWebhooks` | Addresses that receive webhooks |
