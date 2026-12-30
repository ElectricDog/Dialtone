// Win32 operations which can reenter the window procedure run without an App borrow.
use super::*;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*},
    UI::Shell::*,
};
pub const SWITCH: u32 = WM_APP + 12;
pub const TRAY: u32 = WM_APP + 13;
pub const HIDE: u32 = WM_APP + 14;
pub const PIN: u32 = WM_APP + 15;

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
        ))
    });
    let Some((uri, title, by, artist, album)) = snapshot else {
        return;
    };
    let Some(url) = crate::interactions::share_url(&uri) else {
        return;
    };
    let mut rows = vec![];
    if uri.starts_with("spotify:track:") {
        rows.push((1, "Add to queue"))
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
    let choice = menu(h, &rows);
    if matches!(choice, 2 | 3) && APP.with(|c| c.borrow().as_ref().is_some_and(|a| a.mini)) {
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
                    if let Some(s) = &a.live {
                        s.engine.control.add(&uri)?
                    }
                }
                2 | 3 => {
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
