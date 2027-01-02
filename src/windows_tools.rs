// Win32 operations which can reenter the window procedure run without an App borrow.
use super::*;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*, Registry::*},
    UI::Shell::*,
};
pub const SWITCH: u32 = WM_APP + 12;
pub const TRAY: u32 = WM_APP + 13;
pub const HIDE: u32 = WM_APP + 14;
pub const PIN: u32 = WM_APP + 15;
pub const SHOW: u32 = WM_APP + 16;
pub const COMMAND: u32 = WM_APP + 17;

const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
fn startup_command() -> anyhow::Result<Vec<u16>> {
    let exe = std::env::current_exe()?;
    let line = wide(&format!("\"{}\" --background", exe.display()));
    anyhow::ensure!(
        line.len() <= 260,
        "Move Dialtone to a folder with a shorter path first."
    );
    Ok(line)
}
/// On only when Windows would start this exact copy.
pub fn startup() -> bool {
    let Ok(want) = startup_command() else {
        return false;
    };
    let mut have = [0u16; 262];
    let mut size = size_of_val(&have) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            w!("Dialtone"),
            RRF_RT_REG_SZ,
            null_mut(),
            have.as_mut_ptr().cast(),
            &mut size,
        )
    } == 0;
    found && have.starts_with(&want)
}
pub fn set_startup(on: bool) -> anyhow::Result<()> {
    let code = unsafe {
        if on {
            let line = startup_command()?;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                w!("Dialtone"),
                REG_SZ,
                line.as_ptr().cast(),
                (line.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Dialtone"))
        }
    };
    // 2: already absent.
    anyhow::ensure!(
        code == 0 || !on && code == 2,
        "Windows did not save the startup setting ({code})."
    );
    Ok(())
}
/// Hidden in the tray: give back artwork memory and wake less often.
pub fn sleep(h: HWND) {
    unsafe {
        SetTimer(h, 1, 1000, None);
    }
    APP.with(|c| {
        if let Ok(mut guard) = c.try_borrow_mut()
            && let Some(app) = guard.as_mut()
        {
            app.art.release();
        }
    });
}

pub fn copy(h: HWND, s: &str) -> anyhow::Result<()> {
    let data = wide(s);
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        anyhow::ensure!(!mem.is_null(), "Clipboard allocation failed");
        let dest = GlobalLock(mem);
        if dest.is_null() {
            GlobalFree(mem);
            anyhow::bail!("Could not lock clipboard memory")
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest.cast::<u16>(), data.len());
        GlobalUnlock(mem);
        if OpenClipboard(h) == 0 {
            GlobalFree(mem);
            anyhow::bail!("Clipboard busy. Try again.")
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            anyhow::bail!("Clipboard copy failed")
        }
    }
    Ok(())
}

pub fn menu(h: HWND, entries: &[(usize, &str)]) -> i32 {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        for &(id, title) in entries {
            AppendMenuW(
                menu,
                if id == 0 { MF_SEPARATOR } else { MF_STRING },
                id,
                wide(title).as_ptr(),
            );
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(h);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            h,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(h, WM_NULL, 0, 0);
        choice
    }
}
pub fn tray(h: HWND, add: bool) -> bool {
    unsafe {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = h;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = LoadIconW(GetModuleHandleW(null()), 101usize as *const u16);
        let tip = wide("Dialtone • Right-click for controls");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data) != 0
    }
}
pub fn switch(h: HWND) {
    let state = APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let app = guard.as_mut()?;
        if app.live.is_none() || app.info {
            return None;
        }
        app.mini = !app.mini;
        app.hover = None;
        app.zones.clear();
        app.drag = None;
        Some((app.mini, app.restore.take()))
    });
    let Some((mini, restore)) = state else { return };
    unsafe {
        if mini {
            let mut place = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..zeroed()
            };
            GetWindowPlacement(h, &mut place);
            APP.with(|c| {
                if let Some(app) = c.borrow_mut().as_mut() {
                    app.restore = Some(place)
                }
            });
            if IsZoomed(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetWindowLongPtrW(
                h,
                GWL_STYLE,
                (WS_OVERLAPPEDWINDOW & !(WS_MAXIMIZEBOX | WS_THICKFRAME)
                    | WS_VISIBLE
                    | WS_CLIPCHILDREN) as isize,
            );
            let mut r = rect(0, 0, 440, 164);
            AdjustWindowRect(&mut r, GetWindowLongPtrW(h, GWL_STYLE) as u32, 0);
            SetWindowPos(
                h,
                HWND_TOP,
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOMOVE | SWP_FRAMECHANGED,
            );
        } else {
            SetWindowLongPtrW(
                h,
                GWL_STYLE,
                (WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN) as isize,
            );
            SetWindowPos(
                h,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            if let Some(place) = restore {
                SetWindowPlacement(h, &place);
            }
        }
        APP.with(|cell| {
            if let Some(a) = cell.borrow_mut().as_mut() {
                a.pinned = false;
                a.layout(h);
            }
        });
        SetFocus(h);
        invalidate(h);
    }
}
pub fn restore(h: HWND) {
    unsafe {
        SetTimer(h, 1, 250, None);
        APP.with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut()
                && let Some(app) = guard.as_mut()
            {
                app.art_dirty = true;
            }
        });
        ShowWindow(h, SW_SHOW);
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
        tray(h, false);
        invalidate(h);
    }
}
pub fn context(h: HWND, x: i32, y: i32) {
    let snapshot = APP.with(|cell| {
        let app = cell.try_borrow().ok()?;
        let a = app.as_ref()?;
        if a.info || a.live.is_none() {
            return None;
        }
        if a.mini || y >= a.height - 110 {
            return Some((
                a.now.uri.clone(),
                a.now.name.clone(),
                a.now.by.clone(),
                a.now.artist_detail.clone(),
                a.now.album_detail.clone(),
                a.now.credits.clone(),
                None,
            ));
        }
        if let View::Open(d, _) = &a.req.view
            && d.is_artist()
            && y >= 70
            && y < 180
            && x > 260
            && !a.studio.open()
        {
            return Some((
                d.uri.clone(),
                d.name.clone(),
                String::new(),
                None,
                None,
                vec![d.clone()],
                None,
            ));
        }
        let (_, zone) = a.hit(x, y)?;
        let i = match zone {
            Hit::Row(i) | Hit::By(i) | Hit::Album(i) | Hit::Add(i) => i,
            _ => return None,
        };
        let t = a.rows.rows.get(i)?;
        Some((
            t.uri.clone(),
            t.name.clone(),
            t.artist(),
            t.artist_detail(),
            t.album_detail(),
            if t.uri.starts_with("spotify:artist:") {
                vec![t.detail()]
            } else {
                t.credits()
            },
            match &a.req.view {
                View::Open(d, _) if d.uri.starts_with("spotify:playlist:") => Some(d.clone()),
                _ => None,
            },
        ))
    });
    let Some((uri, title, by, artist, album, credits, list)) = snapshot else {
        return;
    };
    let Some(url) = crate::interactions::share_url(&uri) else {
        return;
    };
    let mut rows = vec![];
    if uri.starts_with("spotify:track:") {
        rows.push((1, "Add to queue"));
        rows.push((8, "Add to playlist…"));
        if list.is_some() {
            rows.push((9, "Remove from this playlist…"))
        }
    }
    if artist.is_some() {
        rows.push((2, "Go to artist"))
    }
    if album.is_some() {
        rows.push((3, "Go to album"))
    }
    if !rows.is_empty() {
        rows.push((0, ""))
    }
    rows.extend([(4, "Copy Spotify link"), (5, "Copy title")]);
    if !by.is_empty() {
        rows.push((6, "Copy artists"))
    }
    rows.push((7, "Open in Spotify"));
    let labels = APP.with(|c| {
        let guard = c.borrow();
        credits
            .iter()
            .map(|d| {
                format!(
                    "{}   ·   {}",
                    if guard
                        .as_ref()
                        .is_some_and(|a| a.studio.blocked.contains_key(&d.uri))
                    {
                        "Allow this artist"
                    } else {
                        "Don’t play this artist"
                    },
                    d.name.replace('&', "&&")
                )
            })
            .collect::<Vec<_>>()
    });
    if !labels.is_empty() {
        rows.push((0, ""))
    }
    for (i, label) in labels.iter().enumerate() {
        rows.push((100 + i, label.as_str()))
    }
    let choice = menu(h, &rows);
    if choice == 9
        && unsafe {
            MessageBoxW(
                h,
                wide(&format!(
                    "Remove every copy of “{title}” from this playlist?"
                ))
                .as_ptr(),
                w!("Dialtone"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            )
        } != IDYES
    {
        return;
    }
    if matches!(choice, 2 | 3 | 8) && APP.with(|c| c.borrow().as_ref().is_some_and(|a| a.mini)) {
        switch(h);
    }
    if choice == 0 {
        return;
    }
    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(a) = guard.as_mut() else { return };
        let result = (|| -> anyhow::Result<()> {
            match choice {
                1 => {
                    anyhow::ensure!(!a.studio.muted(&credits), "This artist is blocked");
                    a.enqueue(&uri)?
                }
                8 => {
                    a.set_panel(h, Panel::Closed)?;
                    a.studio.adding = Some(uri);
                    a.studio.naming = None;
                    a.navigate(View::Playlists)
                }
                9 => {
                    if let Some(d) = list {
                        a.send_op(Command::Remove(d, uri))?
                    }
                }
                v if v >= 100 => {
                    if let Some(d) = credits.get((v - 100) as usize) {
                        a.studio.toggle(d)?;
                        a.error = if a.studio.blocked.contains_key(&d.uri) {
                            "Blocked in Dialtone"
                        } else {
                            "Artist allowed"
                        }
                        .into();
                    }
                }
                2 | 3 => {
                    a.set_panel(h, Panel::Closed)?;
                    if let Some(d) = if choice == 2 { artist } else { album } {
                        a.navigate(View::Open(d, ArtistTab::Releases))
                    }
                }
                4 => copy(h, &url)?,
                5 => copy(h, &title)?,
                6 => copy(h, &by)?,
                7 => auth::open_browser(&url)?,
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = result {
            a.error = e.to_string()
        }
        invalidate(h)
    });
}
