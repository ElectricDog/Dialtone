# Dialtone Studio for Windows x64

Dialtone uses the Spotify Web API for browsing and Spotify Soloist for local audio. Soloist runs separately. This is an independent client.

[Download the latest Windows release](https://github.com/ElectricDog/Dialtone/releases/latest) · [Build status](https://github.com/ElectricDog/Dialtone/actions/workflows/release.yml)

## Install and update

For a first install, extract **Dialtone-Windows-x64.zip** to a writable folder. Use the official Spotify Soloist executable separately as described below. If upgrading from 1.4 or earlier, close Dialtone and replace Dialtone.exe once. Existing settings and Soloist credentials stay in place.

From 1.5.0 onward, choose **Check for updates** on the sign-in screen or in Settings. Select **Download** when a newer release is available, then **Restart & install** when ready. Restart interrupts playback. If you quit before choosing restart the staged download is discarded.

The updater checks the public ElectricDog/Dialtone repository ID and stable release tag, downloads Dialtone.exe over HTTPS, and checks its size and GitHub-provided SHA-256 digest before installation. It requires no GitHub token or Spotify sign-in. The previous executable stays in the same folder with a backup name. If necessary, close Dialtone and restore the backup by renaming it Dialtone.exe. Updates do not replace Soloist or the documentation. Builds are unsigned. The digest checks download integrity and is not a publisher signature. Keep antivirus protection enabled.

## Publishing a release

The Windows release workflow runs when Cargo.toml changes on main. For a new release, increase the stable package version, update Cargo.lock and push both with the tested changes. Actions runs the tests, builds Windows x64, then publishes Dialtone.exe and Dialtone-Windows-x64.zip. Do not reuse a published version tag.

## Desktop controls

This release takes inspiration from [Spotifast](https://github.com/crmne/spotifast). These controls use Dialtone's existing Windows UI and Soloist session.

- Click **Mini** or press F2 with the main window focused. Click **Pin** or press Q to keep it on top. Use **Full**, F2 or Escape to return. The mini player includes the timeline, queue transport, shuffle, repeat, mute, volume and heart.
- Click **Tray** or press F3 to hide the window and continue playback. Click the notification icon to return. Right-click it for transport controls, switching window size or quitting. Windows may put the icon under the overflow arrow. Closing the window still exits Dialtone.
- Right-click a song, a cover card or the now-playing bar to copy its Spotify link, title or artist names, or open Spotify. Queue and artist/album navigation appear for supported items when metadata is available.
- Use the arrows on Home to browse up to 20 items per row. Only visible covers and the current song need artwork requests.
- Choose Mint, Sky, Iris or Peach in Settings. The preference is saved in %LOCALAPPDATA%/Dialtone/accent.
- Windows play/pause, next and previous media commands work when routed to the app. Shortcuts require focus outside the search box. Press Escape to leave search.

## Explore music

Home shows recent albums, albums from long-term favorites outside your recent rotation, and top artists. See all opens the corresponding collection. Dialtone keeps recent history in memory for 30 seconds and personal rankings for two minutes. Use refresh to update the current view.

- **Recently played** has Songs, Albums and Playlists. The last 50 tracks supply the album covers and any available playlist contexts. A missing context cannot identify the playlist. Six playlists are resolved per page.
- **Made for you** is a Dialtone selection. For you combines releases from up to three recent top artists with albums from longer-term favorites, excluding recent albums. Rediscover selects long-term top songs outside your last 50 plays. Saved mixes looks for mix titles like Discover Weekly, Daily Mix, Release Radar and daylist in your first 150 saved playlists. Spotify's full personalized feed is unavailable.
- **Artist pages** have Releases, Songs, Featured on and Playlists. Featured on uses Spotify's Appears On credits. Playlists searches for This Is and Radio by artist name. Results can include fan playlists. Check the owner. Some Spotify playlists are omitted from search or hide their track list. Try Play all or Open in Spotify.
- The original Songs, Artists, Albums and Playlists search tabs are unchanged.

## Settings and audio quality

Settings displays the quality reported by Soloist, including bit depth when available. To request higher quality on a supported device, play through Dialtone, open Spotify on mobile, tap the device icon, select the playing device and choose Change quality settings. Pick Lossless if offered. See [Spotify's quality instructions](https://support.spotify.com/us/article/lossless-audio-quality/).

Normalization, starting volume and exclusive mode save in %LOCALAPPDATA%/Dialtone/audio.json. They apply next time Dialtone launches Soloist. If Soloist was started manually, close it with Ctrl+C and restart Dialtone with the official soloist.exe alongside it. Exclusive mode may block audio from other apps. It does not change the source quality. Auto normalization keeps the level previously saved in Soloist.

## Output and controls

After pairing, click Use Dialtone next to the heart or press D. To activate this computer each time the app starts, open Settings and turn on Use Dialtone on startup. This preference takes effect immediately and is saved locally. It can interrupt playback on another device. It changes the active Spotify Connect receiver. Windows still selects the physical speakers or headphones.

Click the speaker or press M to mute and restore. After you release the volume slider, the chosen value stays visible until Soloist confirms it, an error arrives or three seconds pass. The heart saves or removes the playing song from Liked songs. Backspace goes back when the search box is unfocused.

Top artists and Top songs show your personal rankings. Recently played shows up to 50 songs. Artist pages request a profile photo if the original song supplied only the artist name and URI. Initials stand in while loading or when the image is unavailable.

## Connect

1. Extract the Windows ZIP. Put Dialtone.exe beside the official soloist.exe from [Spotify](https://developer.spotify.com/personal/documentation/soloist/tutorials/getting-started). Use a folder you trust. Soloist is distributed separately.
2. In your [Spotify Developer Dashboard](https://developer.spotify.com/dashboard) Web API app, register the exact redirect URI `http://127.0.0.1:8888/callback`. Use an account allowed to access the app.
3. Launch Dialtone.exe. Enter your Dashboard **Client ID** in the top field. Never enter a client secret. The ID is remembered locally.
4. **Already configured Soloist? Leave the second field empty.** If Soloist is waiting in PowerShell with WebSocket enabled, leave it running. To save a new key, stop Soloist first with Ctrl+C and paste the Soloist API key into the masked second field. This replaces the previous key in Soloist's data directory. Saving does not prove the key is valid.
5. Click **Connect Spotify & Soloist**. Approve the browser prompt if asked. If the sidebar says Pair Soloist, open Spotify on the same network with the same account and choose **Dialtone** in the Devices picker. Wait for Soloist online.

If no running instance is found, Dialtone launches Soloist in the background and stops that instance on exit. To run Soloist manually in PowerShell, open its folder and run

    .\soloist.exe --device-name "Dialtone" --ws 127.0.0.1:0

Keep the control socket on loopback. Any local process with access to that socket can send commands. If an old session blocks startup, close other instances and run the command above. Use Settings to read errors. If Spotify rejects a playlist, its contents may be unavailable through your app's API access. Try a playlist you own. Play all sends the collection URI directly to Soloist.

## Explore

- Search and press Enter, then pick Songs, Artists, Albums or Playlists. Click an artist for releases or matching songs. Songs uses search filtered by artist ID, so results can be incomplete. Back returns to the previous view and page.
- Click an album or playlist cover to open it. Click a song title to play that URI, an artist or album name to browse when linked, or + to queue the track. Play all starts the album or playlist as a collection. Play queue shows up to 20 upcoming items.
- Space toggles playback. N and P skip. Left and right seek. Up and down adjust volume. Slash focuses search. J and K move selection. Enter opens it. Drag the timeline or volume slider. The buttons beside previous and next toggle shuffle and collection repeat.
- The RAM display measures Dialtone alone. Artwork loads off the UI thread. The 32-entry thumbnail cache uses up to 3.125 MiB of pixel storage, excluding temporary decoding buffers, queued images and other app memory.

## Build and configuration

Use Rust 1.89 or later. For Windows MSVC install Visual Studio Build Tools with Desktop development with C++ and the Windows SDK. The prebuilt Windows ZIP needs no Rust tools.

    cargo test --locked
    cargo build --release --locked --bin desktop

Rename target/release/desktop.exe to Dialtone.exe. The native Win32 UI uses GDI and GDI+. Run MSVC builds in Developer PowerShell with the Windows SDK resource compiler rc.exe on PATH. GNU builds require MinGW windres. Tokio handles PKCE, Web API requests, artwork and the Soloist WebSocket. Audio stays in Soloist.

Optional environment variables include SPOTIFY_CLIENT_ID for prefilling setup, DIALTONE_SOLOIST_DATA for a custom Soloist data directory, and DIALTONE_MEMORY=1 for a memory-only Web API session. By default the OAuth refresh token uses the OS credential store. Dialtone passes a newly entered Soloist key to the adjacent executable via standard input. Soloist manages its own storage.

OAuth scopes requested are user-top-read, user-read-recently-played, user-library-modify, user-library-read, playlist-read-private, playlist-read-collaborative, user-read-playback-state and user-read-currently-playing.
