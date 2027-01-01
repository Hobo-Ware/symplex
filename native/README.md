# SymPlex for phones, tablets and televisions

One app for iPhone, iPad, Apple TV, Android, Android TV, and Samsung and LG televisions. It connects to a SymPlex server on your network, and plays your films and shows.

It is made with React Native, in its version for televisions, through Expo. Samsung and LG sets run the same code as a web app. All devices share the same screens, parts and player. A screen has two layouts only where a hand and a remote need different ones: `*.hand.tsx` for touch and `*.far.tsx` for the sofa.

The app reads a few files straight from the web app (`../web/src`): the types of the server's answers, how times and sizes are written, and the subtitle reader. Keep the two folders next to each other.

## Run it

You need [bun](https://bun.sh), and Xcode or Android Studio. `EXPO_TV=1` makes the television version. The native projects differ, so make them again when you switch.

```sh
bun install

bunx expo prebuild --clean              # phones and tablets
EXPO_TV=1 bunx expo prebuild --clean    # televisions

bunx expo run:ios
bunx expo run:android

bun run tv-web                          # Samsung and LG, see below
```

Add `--configuration Release` (iOS) or `--variant release` (Android) for a finished build. Judge speed on that one: the development build is much slower. The Android release is signed with the development key, so sign it with your own before you share it.

## Samsung and LG televisions

Sets from 2020 on: Samsung with Tizen 5.5 or newer, LG with webOS 5 or newer. It has not been tried on a real set yet.

Build the web app, then make one app folder for each maker:

```sh
bun run tv-web                           # writes dist-tv
bun tv-web/pack.ts dist-tv dist/tv       # writes dist/tv/samsung and dist/tv/lg
```

The TV and your computer have to be on the same network. On the first start the set shows a short code: enter it in the web app under Settings, Connect a TV.

What differs from the other televisions:

- LG has no choice of speed. Its player only plays at normal speed.
- Samsung plays through Samsung's own player. At another speed it changes to the browser's player.

### On a Samsung set

1. Install [Tizen Studio](https://developer.samsung.com/smarttv/develop/getting-started/setting-up-sdk/installing-tv-sdk.html). In its Package Manager, under Extension SDK, add TV Extensions and Samsung Certificate Extension.
2. On the TV, open Apps and type `12345` on the remote. Switch Developer mode on, enter your computer's IP address, and restart the TV.
3. In Tizen Studio, open Tools, Device Manager. Add the TV by its IP address in Remote Device Manager, and switch its connection on.
4. Open Tools, Certificate Manager, and make a Samsung TV certificate profile. You sign in with a Samsung account and make an author certificate, then a distributor certificate for your set's DUID (its device ID, filled in from the connected TV). Keep the author certificate: updates need the same one. [Samsung's guide](https://developer.samsung.com/smarttv/develop/getting-started/setting-up-sdk/creating-certificates.html) has the pictures.
5. In Device Manager, right-click the TV and choose Permit to install applications.
6. Sign and install, with the `tizen` and `sdb` tools that come with Tizen Studio:

```sh
tizen package -t wgt -s YOUR_PROFILE -- "$PWD/dist/tv/samsung"
sdb devices                              # shows the TV's name
tizen install -t TV_NAME --name SymPlex.wgt -- "$PWD/dist/tv/samsung"
```

### On an LG set

1. On the TV, install the Developer Mode app from the LG Content Store. Sign in with an [LG developer account](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app) and switch Dev Mode Status on. The TV restarts.
2. Open the app again and switch Key Server on.
3. On your computer, install [LG's command line tools](https://webostv.developer.lge.com/develop/tools/cli-installation). LG recommends Node.js 14.15.1 to 16.20.2 for them.

```sh
npm install -g @webos-tools/cli
ares-setup-device --add tv -i "host=TV_ADDRESS" -i "port=9922" -i "username=prisoner"
ares-novacom --device tv --getkey        # asks for the passphrase the TV shows
ares-package --no-minify --outdir dist/tv dist/tv/lg
ares-install --device tv dist/tv/dev.hoboware.symplex_0.1.0_all.ipk
ares-launch --device tv dev.hoboware.symplex
```

`0.1.0` is the app's version. The build is already minified, so the packager's own step is left out.

Developer mode runs for a limited time, and the Developer Mode app shows what is left. Press EXTEND there, with the TV online, before it runs out. If it runs out, developer mode turns off and SymPlex is removed: switch it on and install again.

## Check it

```sh
bun run check
bun run test
```

## Where things are

| Folder | What is in it |
| --- | --- |
| `src/app` | the pages and their addresses |
| `src/screens` | pages with a layout for the hand and one for the sofa |
| `src/parts` | cards, shelves, buttons and everything else pages are made of |
| `src/player` | the player, its controls and how it asks the server for a film |
| `src/lib` | the connection to the server, and what the app remembers |
| `src/look` | colours and sizes |
| `src/tv` | what Samsung and LG sets need in place of the native parts: video, the remote, storage |
| `tv-web` | the manifests and pictures of the Samsung and LG apps |
| `scripts` | the web build for those sets |

## Not in it yet

Music, photos, live TV, downloads, casting to a Chromecast, and a light look. Subtitles do not show in the small picture-in-picture window.
