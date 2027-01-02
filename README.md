# Dialtone

A small, fast Spotify player for Windows. It plays music on your PC, shows your playlists, albums and lyrics, and uses very little memory.

**[Download the latest version](https://github.com/ElectricDog/Dialtone/releases/latest)**

Dialtone is an independent project. It is not made by Spotify.

## What you need

- A 64-bit Windows PC
- Spotify Premium
- About 10 minutes for the first setup

Dialtone works together with **Soloist**, a free player made by Spotify. Dialtone is the window you click in. Soloist plays the sound. You download Soloist from Spotify, and Dialtone runs it for you in the background.

## Set it up

You only do this once.

### 1. Put the two apps in one folder

1. Make a folder that you will keep, such as `Documents\Dialtone`.
2. Download **Dialtone-Windows-x64.zip** from the [latest release](https://github.com/ElectricDog/Dialtone/releases/latest) and extract it into that folder.
3. Download Soloist for Windows from [Spotify's Soloist page](https://developer.spotify.com/personal/documentation/soloist/tutorials/getting-started). Extract it and put `soloist.exe` in the same folder, next to `Dialtone.exe`.

### 2. Get your Client ID

This lets Dialtone show your library.

1. Open the [Spotify developer dashboard](https://developer.spotify.com/dashboard) and log in with your normal Spotify account.
2. Click **Create app**. Any name and description will do.
3. Under **Redirect URI**, enter exactly this:

   ```
   http://127.0.0.1:8888/callback
   ```

4. Save, then copy the **Client ID**. You do not need the client secret. Never paste it into Dialtone.

If you already have an app there, you can use it. Add the address above to its redirect URIs.

### 3. Get your Soloist API key

This lets Soloist play music. Open the [Soloist API key page](https://developer.spotify.com/dashboard/soloist), generate a key and copy it. Keep it private.

### 4. Connect

1. Open `Dialtone.exe`. Windows may show a warning because the app is not signed.
2. Paste the **Client ID** in the first box and the **Soloist API key** in the second. If Soloist already has your key, leave the second box empty.
3. Click **Connect Spotify & Soloist** and approve the page that opens in your browser.
4. If Dialtone says **Pair Soloist**, open Spotify on your phone or PC. Use the same account and the same network. Open the devices list and pick **Dialtone**.

When you see **Soloist online** in the bottom left, you are ready to play music. Next time, Dialtone signs in by itself.

## Using Dialtone

**Play music.** Click a cover to open it, then click a song. The rest of that album or playlist keeps playing after it. Click **+** to add a song to the queue.

**Shuffle and repeat.** They sit on either side of the playback buttons. A lit icon with a dot means on. Click repeat once for the whole list, again for one song (the icon shows a 1), and again to turn it off.

**Lyrics.** Click **Lyrics** at the top. Click any line to jump to that part of the song. The first time, Dialtone asks before it looks up lyrics online.

**Playlists.** To make one, click **New playlist** on the Playlists page, type a name in the box at the top and press Enter. Right-click a song to add it to a playlist or remove it.

**Play queue.** Drag songs to change the order, then click **Play order**. Turn shuffle off first.

**Mini player.** Click **Mini** for a small window. Use the pin to keep it on top of other windows.

**Keep playing in the background.** Click **Tray** to hide the window. Click the Dialtone icon near the clock to bring it back. Right-click the icon to quit.

**Taskbar menu.** Right-click the Dialtone icon in the taskbar to play, pause, skip, like the song, switch to the mini player or quit.

**Play somewhere else.** Click the text under the volume slider to choose another Spotify device.

**Hide an artist.** Right-click a song or artist and choose **Don't play this artist**. Undo it in **Settings → Blocked**.

### Handy settings

| Setting | What it does |
|---|---|
| Start with Windows | Opens Dialtone when you sign in to Windows |
| Close button hides to tray | Keeps music playing when you close the window |
| Local output at start | Makes this PC the active Spotify player when Dialtone opens |
| Accent color | Changes the button color. **Album** matches the cover that is playing |
| Check for updates | Downloads and installs the newest Dialtone |

### Keyboard shortcuts

These work when you are not typing in the search box. Press Esc to leave it.

| Key | Action |
|---|---|
| Space | Play or pause |
| N / P | Next or previous song |
| Left / Right | Go back or forward 10 seconds |
| Up / Down | Volume |
| M | Mute |
| / | Search |
| J / K, then Enter | Move through a list, then open or play |
| Backspace | Go back |
| D | Choose where to play |
| F2 | Mini player |
| F3 | Hide to tray |

The media keys on your keyboard work too.

## If something goes wrong

**"Your Soloist build expired."** Spotify makes each Soloist build stop working after 90 days. Close Dialtone, download Soloist again and replace the old `soloist.exe`.

**It says Pair Soloist.** Open Spotify on the same network with the same account, then pick **Dialtone** in the devices list.

**The browser shows a redirect error.** The redirect URI in your Spotify app must match `http://127.0.0.1:8888/callback` exactly.

**"Soloist stopped. Reconnecting…"** Wait a moment. Dialtone restarts Soloist and continues your song. If it gives up after five tries, press play.

**"Spotify could not open the whole list."** The song plays on its own, so shuffle and repeat have no list to use. Wait a moment and click the song again.

**A playlist opens but shows no songs.** Spotify does not let apps read every playlist. Try **Play all** or **Open in Spotify**.

**There are no lyrics.** Not every song has timed lyrics.

**You want to sign in again or change your key.** Quit Dialtone, then hold Shift while you open it. The setup screen comes back.

**The new version has a problem.** Updates keep the old version in the same folder as a backup. Close Dialtone and rename the backup to `Dialtone.exe`.

Something else? [Open an issue](https://github.com/ElectricDog/Dialtone/issues) and say what you clicked and what you saw.

## Privacy

- Your Spotify login is kept in Windows Credential Manager. Soloist stores its own key.
- Lyrics come from [LRCLIB](https://lrclib.net). Dialtone sends the song name, artist, album and length, only after you allow it. It never sends your Spotify login.
- Settings, saved lyrics and blocked artists stay on your PC in `%LOCALAPPDATA%\Dialtone`.

## More details

<details>
<summary><b>Sound quality and audio settings</b></summary>

Settings shows the quality that Soloist reports. To change it, play something through Dialtone, open Spotify on your phone, tap the device icon, select Dialtone and open its quality settings. Choose Lossless if it is offered. See [Spotify's guide](https://support.spotify.com/us/article/lossless-audio-quality/).

Normalization, starting volume and exclusive output apply the next time Soloist starts, so restart Dialtone after changing them. Exclusive output can silence other apps. It does not raise the quality.

Dialtone plays through the output that Windows has selected.

</details>

<details>
<summary><b>What the pages show</b></summary>

- **Home** shows albums you played recently, albums from your long-term favorites and your top artists.
- **Made for you** is put together by Dialtone from your own listening. Spotify does not share its full personal feed with apps. **Saved mixes** finds mixes such as Discover Weekly among your first 150 saved playlists.
- **Recently played** covers your last 50 songs.
- **Artist pages** find songs and playlists by searching, so they can be incomplete or include playlists made by fans.
- **Liked songs** plays up to 100 songs, starting from the one you click.
- A song from **Search** plays alone, then Spotify continues with similar music.

</details>

<details>
<summary><b>Limits to know about</b></summary>

- Dialtone cannot reorder Spotify's live queue. **Play order** starts your edited list as a new one. **Reset**, or leaving the page, drops your changes.
- Removing a song from a playlist can remove every copy of it.
- Blocking an artist works only in Dialtone, while it is running. You may hear the start of a song before it skips.
- When you play on another device, the display refreshes about every four seconds.
- Saved lyrics are kept for up to 500 songs. Delete a file in `%LOCALAPPDATA%\Dialtone\lyrics` to look that song up again.
- The memory number in the corner is for Dialtone alone, not Soloist. Task Manager usually shows a lower number, because it leaves out memory shared with other apps.

</details>

<details>
<summary><b>How updates work</b></summary>

**Check for updates** looks at this repository's releases. It downloads `Dialtone.exe`, checks its size and SHA-256 digest, and installs it when you click **Restart & install**. That interrupts the music. If you quit first, the download is discarded.

The digest shows that the download arrived intact. It is not a publisher signature, because builds are unsigned. Updates never touch Soloist.

</details>

<details>
<summary><b>Advanced options</b></summary>

`Dialtone.exe --setup` opens the setup screen once.

These commands control the Dialtone that is already open. You can use them with a Stream Deck or a macro key:

| Command | What it does |
|---|---|
| `Dialtone.exe --play-pause` | Play or pause |
| `Dialtone.exe --next` | Next song |
| `Dialtone.exe --previous` | Previous song |
| `Dialtone.exe --like` | Like or unlike the song |
| `Dialtone.exe --mini` | Switch between the mini player and full size |
| `Dialtone.exe --quit` | Quit |

| Environment variable | What it does |
|---|---|
| `SPOTIFY_CLIENT_ID` | Fills in the Client ID |
| `DIALTONE_SOLOIST_DATA` | Uses a different Soloist data folder |
| `DIALTONE_MEMORY=1` | Does not save the Spotify login or lyrics |

You can run Soloist yourself before opening Dialtone:

```
.\soloist.exe --device-name "Dialtone" --ws 127.0.0.1:0
```

Keep the address on `127.0.0.1`. Any program that can reach it can control playback. To save a new key in Dialtone, stop Soloist first with Ctrl+C.

</details>

<details>
<summary><b>For developers</b></summary>

You need Rust 1.89 or later, plus Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. Run these in Developer PowerShell so that `rc.exe` is available:

```
cargo test --locked
cargo build --release --locked --bin desktop
```

Rename `target/release/desktop.exe` to `Dialtone.exe`. MinGW builds need `windres`.

The interface uses Win32 with GDI and GDI+. Tokio handles sign-in, the Spotify Web API, artwork and the Soloist WebSocket. Audio stays in Soloist. The artwork cache normally holds 32 covers, about 3 MB, and grows only when a wide window shows more.

**Publishing a release:** raise the version in `Cargo.toml`, update `Cargo.lock` and push to `main`. GitHub Actions tests, builds and publishes it. Do not reuse a version number.

**Spotify permissions requested:** playlist-modify-private, playlist-modify-public, user-modify-playback-state, user-top-read, user-read-recently-played, user-library-modify, user-library-read, playlist-read-private, playlist-read-collaborative, user-read-playback-state, user-read-currently-playing.

</details>

## Credits

Some features were inspired by [Spotifast](https://github.com/crmne/spotifast). Lyrics come from [LRCLIB](https://lrclib.net). Licenses for the libraries Dialtone uses are in [THIRD-PARTY.txt](THIRD-PARTY.txt).
