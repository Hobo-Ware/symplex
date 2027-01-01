# SymPlex for phones, tablets and televisions

One app for iPhone, iPad, Apple TV, Android and Android TV. It connects to a SymPlex server on your network, and plays your films and shows.

It is made with React Native, in its version for televisions, through Expo. All devices share the same screens, parts and player. A screen has two layouts only where a hand and a remote need different ones: `*.hand.tsx` for touch and `*.far.tsx` for the sofa.

The app reads a few files straight from the web app (`../web/src`): the types of the server's answers, how times and sizes are written, and the subtitle reader. Keep the two folders next to each other.

## Run it

You need [bun](https://bun.sh), and Xcode or Android Studio. `EXPO_TV=1` makes the television version. The native projects differ, so make them again when you switch.

```sh
bun install

bunx expo prebuild --clean              # phones and tablets
EXPO_TV=1 bunx expo prebuild --clean    # televisions

bunx expo run:ios
bunx expo run:android
```

Add `--configuration Release` (iOS) or `--variant release` (Android) for a finished build. Judge speed on that one: the development build is much slower. The Android release is signed with the development key, so sign it with your own before you share it.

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

## Not in it yet

Music, photos, live TV, downloads, casting to a Chromecast, and a light look. Subtitles do not show in the small picture-in-picture window.
