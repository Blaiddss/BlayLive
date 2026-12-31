<p align="center"><img src="docs/icone.png" width="112" alt="BlayLive logo"></p>

<h1 align="center">BlayLive</h1>

<p align="center"><a href="README.md"><img src="docs/brasil.svg" height="14" alt=""> Português</a> &nbsp;·&nbsp; <img src="docs/eua.svg" height="14" alt=""> <b>English</b></p>

<p align="center">Stream your screen, an app or a game through a short link.<br>Viewers just open the link, on a computer or phone. And save clips of what just happened.</p>

<p align="center"><a href="../../releases/latest/download/BlayLive.exe"><b>Download for PC</b></a> · Windows 10 and 11 · 11 MB<br><a href="../../releases/download/android-v2.0.1/BlayLive.apk"><b>Download for Android</b></a> · Android 10 or newer · 1 MB<br>Free · <a href="https://blaiddss.github.io/BlayLive/">Website</a></p>

![BlayLive window](docs/tela-en.png)

<sub>Illustrative image. Minecraft is a trademark of Microsoft; BlayLive is not affiliated with it.</sub>

## How to use

1. Download and open `BlayLive.exe`. It is a single file: nothing to install and no account.
2. Choose **Entire screen** or **App / game**.
3. Click **Go live**, copy the link and send it to whoever will watch.

### Clips

In the **Clip** tab, click **Turn clips on** and press **F8** when something cool happens: the last 30 seconds become a video on your PC. You choose the length, the shortcut, the quality and the folder. It works with or without a stream running.

The clip sound is up to you too: record all PC sound or just one speaker, add your voice with a microphone and set the volume of each one. The microphone is off by default and never goes in the stream.

![BlayLive Clip tab](docs/clipar-en.png)

The app is available in English and Portuguese. Switch in the Settings tab, with no restart.

<a id="android"></a>

## On your phone (Android)

![BlayLive on a phone: Stream, Clip and Settings](docs/celular-en.png)

1. Download `BlayLive.apk` and tap it. Android asks you to allow **installing unknown apps**, because it does not come from the store.
2. Tap **Go live** to get the link, or **Turn clips on**.
3. To save a clip inside a game, use the BlayLive notification, the Clip button in quick settings or the floating button.

The link, the clips, the quality, the five themes and both languages work as on the PC. What is different on the phone:

- **Discord sound:** never in the stream, as on the PC. Clips do not include call voices either, because Android does not let any app record them.
- **One app only:** needs Android 14 or newer. Before that, the entire screen is shown.
- **Clip sound:** you can record your voice with the phone's microphone, a wired headset or a USB one, and set its volume and the phone's. Android does not let apps pick a speaker: everything that plays is recorded. Bluetooth headset microphones are left out, because they only record in call mode.
- **Volume at zero:** clips do not have the phone sound, because Android would hand over even what nobody is hearing. To record it anyway, turn on **Record sound with the volume at zero**, under More options in the Clip tab.
- **Updates:** when a new version is out, a button shows up inside the app.
- **Quality:** up to 1440p, never larger than the phone screen.
- **Rotating the phone** restarts the clip buffer.

## The blue Windows warning

The first time, Windows may show "Windows protected your PC". This happens with new apps that have no paid certificate. To open it: **More info → Run anyway**.

You don't have to take our word for it. Since version 1.0.1, `BlayLive.exe` is built by GitHub itself, from the code on this page, and gets a provenance attestation. To check it with the [GitHub CLI](https://cli.github.com):

```powershell
gh attestation verify BlayLive.exe --repo Blaiddss/BlayLive
```

Always download from this page.

<a id="privacidade-e-remoção"></a>

## Privacy and removal

- BlayLive has no account, no ads and no usage tracking.
- Only what you choose is streamed, and only while you are live. The video travels through Cloudflare's network to whoever opened the link.
- Clips stay on your PC only. With them on, the last seconds are kept in memory (long clips also use temporary files) and are erased as time goes by. They only become a video when you press the shortcut.
- The microphone only opens with clips on and after you pick one. Your voice stays in the clips only.
- The video goes through the BlayLive server, on Cloudflare, and is not recorded. The server stores only the link code and, with the Discord option on, the current preview. Everything is erased when the stream ends.
- The link code changes with every stream, and the old one stops working.
- To remove it, delete `BlayLive.exe` and the `%LOCALAPPDATA%\BlayLive` folder. On Android, uninstall it like any app.

Who the app talks to over the internet:

| When | Who | What is sent |
|---|---|---|
| On opening and every 6 hours (PC only) | GitHub | A check for a new version. The download only starts if you click update |
| On opening, at most once an hour (Android only) | BlayLive website (GitHub Pages) | A check for a new version. The download only starts if you tap update, and it comes from GitHub |
| While the app is open | BlayLive server, on Cloudflare | A question to know whether the servers are available |
| While streaming | BlayLive server, on Cloudflare | The link code, and the picture and sound when someone is watching |
| While streaming | Whoever opens the link, through the server | The picture and sound you chose |
| While streaming, with the Discord option on | Discord | The link, how many people are watching and one preview per minute |

As with any internet access, these services receive your IP address. See the privacy policies of [GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) and [Cloudflare](https://www.cloudflare.com/privacypolicy/).

## Code signing policy

**Status:** BlayLive releases are **not** code-signed yet. We have applied to the [SignPath Foundation](https://signpath.org) for free open source code signing, and the application has not been approved. If it is, the certificate will be issued to the SignPath Foundation.

- **Committers, reviewers and approvers:** [Blaiddss](https://github.com/Blaiddss)
- **Build:** every PC release is built by [GitHub Actions](.github/workflows/release.yml) from the code on this page. The Android APK is built and signed by Blaiddss, from the same code (`android/`).
- **Privacy policy:** [Privacy and removal](#privacy-and-removal)

## What it does

- **One app or the whole screen.** In app mode, only that app's sound is sent. In full screen mode, the PC's sound is sent.
- **Clips:** keeps the last 30 seconds, 1 minute, 5 minutes or any length you like (up to 20 minutes), of the entire screen or one window. A shortcut of one or two keys saves an MP4, even inside a game. You can record your voice too, with separate volumes. Off by default.
- **The Discord app is never in the stream sound.** Only it is muted: games, music and browsers go through normally, including Discord opened in a browser. Clips, which stay on your PC only, include Discord sound.
- **On your Discord profile (PC only):** while you stream, your profile shows a preview, refreshed every minute, and a **Watch Live** button. Discord does not show the button on your own profile: for you, the **▶ Watch Live** line does the same. On by default: whoever sees your profile can see the preview and watch. To turn it off, go to Settings.
- **Windows 10 and 11:** it works the same on both. On Windows 10, you need version 2004 or newer.
- **Your way:** starts with the computer and keeps running in the taskbar arrow when closed, if you want.
- **English or Portuguese,** switched on the spot.
- **Five themes:** Black, Red, Dark blue, Purple and Forest green.
- **Easy updates:** when a new version is out, a button downloads it and replaces the app.
- **Quality:** 720p30, 1080p60, 1440p120 or custom, up to 4K and 120 fps.
- **GPU or CPU,** you choose which one does the work.
- **Change while live:** switch window, quality or GPU/CPU without stopping. The link stays the same.
- **The link opens right away,** and changes with every stream: once you stop, the old one no longer works.
- **Almost no delay:** streaming from a PC with good internet, viewers see things less than 1 second later, with picture and sound always together. If someone's internet fails, their margin grows by itself to avoid freezing. The video is never recorded.
- **Simple player,** in English or Portuguese depending on the viewer's browser: volume, full screen and picture-in-picture.
- **Easy on the graphics card:** only new images are processed. What repeats on screen costs nothing again.
- **Light:** with another window in front and no stream running, it barely uses the CPU.

4K at 120 fps depends on the GPU: an integrated AMD Radeon (Ryzen 5 5500U) reached 65 fps.

## Themes

Black is the one in the picture at the top. Switch any time with the dots in the sidebar.

<table>
  <tr>
    <td align="center"><img src="docs/tema-vermelho-en.jpg" alt="Theme: Red"><br><b>Red</b></td>
    <td align="center"><img src="docs/tema-azul-en.jpg" alt="Theme: Dark blue"><br><b>Dark blue</b></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/tema-roxo-en.jpg" alt="Theme: Purple"><br><b>Purple</b></td>
    <td align="center"><img src="docs/tema-verde-en.jpg" alt="Theme: Forest green"><br><b>Forest green</b></td>
  </tr>
</table>

## How it works

| Part | File | What it does |
|---|---|---|
| Capture | `src/capture.rs`, `src/win10.rs`, `src/gfx.rs`, `src/hdr.rs` | Windows Graphics Capture; scales and converts on the GPU, HDR screens included |
| Video | `src/encoder.rs` | H.264 on the GPU's video chip or on the CPU (Media Foundation) |
| Sound | `src/audio.rs`, `src/procs.rs` | App: only its sound. Entire screen: PC sound without the Discord app. Clips: with Discord and, if you want, the microphone |
| Player | `web/player.html`, `src/server.rs`, `src/mp4.rs` | Video over MoQ or WebSocket, decoded frame by frame (WebCodecs), with a regular player as fallback |
| Clips | `src/clip.rs`, `src/tape.rs`, `src/keys.rs`, `src/popup.rs` | Keeps the last seconds already compressed, watches the shortcut and saves an MP4 |
| Updates | `src/update.rs` | Checks GitHub for a new version, downloads it, verifies the SHA-256 and replaces the `.exe` |
| Link | `src/moq.rs`, `src/relay.rs`, `src/net.rs`, `servidor/worker.js` | Sends the video only once to the server, which delivers it to viewers. Uses Cloudflare's MoQ, with almost no delay, and WebSocket as a fallback |
| Discord profile | `src/discord.rs` | Shows the preview and the watch button, talking to the Discord app open on the PC |
| Interface | `src/ui.rs`, `src/ui/clips.rs`, `src/tray.rs`, `src/lang.rs` | egui, in English and Portuguese |
| Android | `android/` | The same link path, MP4 and clip buffer in Rust; Android screen, sound and encoder in Java |

The link looks like this: `live.blay.workers.dev/29KG9F`. The address is always the same and already exists, so there is nothing to wait for: whoever clicks is in. If the streamer loses their connection, the stream comes back by itself on the same link (see `servidor/LEIA-ME.md`, in Portuguese).

The link code changes with every stream. Switching screen, quality or GPU/CPU while live does **not** change the link.

## Building

You need Rust (`stable-x86_64-pc-windows-gnu`).

If you distribute your own version, use your own server: publish the one in `servidor/` to your account and change the address in `servidor/endereco.txt`.

```powershell
.\build.ps1            # creates BlayLive.exe in the project folder
.\build.ps1 test       # tests
.\build.ps1 test '--' --ignored --test-threads=1   # tests with real sound and internet
```

To build the APK, see [`android/LEIA-ME.md`](android/LEIA-ME.md) (in Portuguese).

`tools/dlltool` replaces the `dlltool` that ships with "gnu" Rust, which depends on an assembler that is not included.

## Known limits

- Video goes through Cloudflare's MoQ, which is in beta: today it is free with no published video limit, but that may change. If it stops, everything goes back to the old route by itself, with about 2 seconds of delay and a daily limit shared by everyone who uses BlayLive.
- Viewers on an old browser or on a network that blocks MoQ (some company networks, and iPhone before iOS 26.4) use the old route, with about 2 seconds of delay.
- The streamer sends the video only once: 1080p60 uses about 8 Mbps of upload, no matter how many people watch.
- The Android app still uses the old route, with about 2 seconds of delay.
- The player's margin starts at just over half a second and shrinks if all goes well. When someone's internet fails, it grows, up to about 4 seconds, and then shrinks by itself. The first hiccups may still cause a short pause.
- If the streamer's internet cannot keep up with the chosen quality, the video gets lighter by itself (less sharp or fewer frames per second) and improves again when possible. An internet connection that stops for several seconds still causes a pause.
- With Discord open **inside the browser**, its call goes into the stream along with the browser's sound.
- Two windows of the same browser share their sound.
- Clipping and streaming together compresses two videos at once. On a weak GPU, use a lower quality in one of them.
- iPhone needs iOS 17.1 or newer.

## License

Open source, [MIT](LICENSE) license. Third-party parts in `licenses/`: the Archivo font (OFL).
