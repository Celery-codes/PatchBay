# PatchBay

A Windows soundboard and virtual microphone. PatchBay mixes your real mic, sound clips and (optionally) the audio of your PC or a single program into one virtual microphone that Discord, Zoom, OBS or any game can use.

## Install

1. Download the **PatchBay_…_x64-setup.exe** file from the [latest release](https://github.com/Celery-codes/PatchBay/releases/latest) and run it.
   Windows may show "Windows protected your PC" because the installer is not code-signed — choose **More info → Run anyway**.
2. On first launch the setup guide installs **VB-CABLE**, the free virtual audio driver PatchBay sends its mix through (one-time, needs admin rights).
3. In your call app, pick **CABLE Output (VB-Audio Virtual Cable)** as the microphone.

PatchBay updates itself: when a new version is published it offers to install it (Settings → Updates).

## What it does

- **Soundboard** — pads with per-sound volume, colour, crop, global hotkeys and one-shot / loop / hold-to-play modes. Import files, drag and drop, or paste a link. Share a pad or a whole folder with a friend as one `.pbsounds` file: copy it, paste it into a chat, and they drag it onto their soundboard.
- **Voice changer** — built-in voices (deep, demon, robot, radio, low quality and more) plus an editor for your own. Affects your mic only. Share a voice as a paste code or a `.pbvoice` file, and switch voices with hotkeys.
- **Autotune** — pulls your voice onto the notes of any key and scale, live, over any voice or on its own. One-click styles, in-key harmonies, echo, reverb and more, with an on/off hotkey.
- **Mic processing** — noise suppression (RNNoise), noise gate, input gain, and a limiter on the output.
- **Audio sharing** — send all system audio, or one program's audio, into the call.
- **Live capture** — a rolling buffer so you can clip the last few seconds after something happens, plus manual recording.
- **Discover** — browse and add community sounds.
- Runs in the tray; closing the window keeps the virtual mic and hotkeys alive.

## How it is built

[Tauri 2](https://tauri.app): a React + TypeScript interface (`src/`) over a Rust core (`src-tauri/`). All audio is native Rust on WASAPI — no browser audio, no helper processes.

| Part | Where |
| --- | --- |
| Mixer, DSP, device streams, decoding | `src-tauri/src/audio/` |
| Settings, routing, hotkeys, tray, window lifecycle | `src-tauri/src/app.rs` |
| Sound library and imports | `src-tauri/src/library.rs` |
| Voice changer engine and built-in voices | `src-tauri/src/audio/voice.rs` |
| Autotune: pitch tracking and correction | `src-tauri/src/audio/autotune.rs` |
| Custom voices, voice hotkeys, share format | `src-tauri/src/voices.rs` |
| Sound pack (`.pbsounds`) format | `src-tauri/src/packs.rs` |
| Commands the UI calls | `src-tauri/src/commands.rs` |
| UI ↔ native bridge | `src/api.ts` |

## Develop

Needs [Node.js](https://nodejs.org) 20+, [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
npm install
npm run app          # run with hot reload
npm run test:rust    # unit tests
npm run dist         # build the installer (src-tauri/target/release/bundle/nsis)
```

Set `PATCHBAY_DATA_DIR` to a folder to run against a throwaway library and settings.

## Release

```
npm run release -- 0.3.0
```

bumps the version, tags and pushes; the GitHub Actions workflow builds the installer, signs the update package and publishes the release. Signing uses the `TAURI_SIGNING_PRIVATE_KEY` repository secret; the matching public key is in `src-tauri/tauri.conf.json`. Keep the private key safe — without it, installed copies cannot be updated.

## License

MIT. VB-CABLE is a product of VB-Audio Software and is downloaded from their site, not distributed with PatchBay.
