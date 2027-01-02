//! The items in the taskbar icon's right-click menu. Windows runs Dialtone again with an argument,
//! and that copy passes the command to the one already open.
use super::*;
use std::ffi::c_void;
use windows_sys::{Win32::System::Com::*, core::GUID};

pub struct Task {
    /// Sent with the COMMAND message. Also the icon's resource number, less 200.
    pub id: usize,
    pub arg: &'static str,
    title: &'static str,
}
const fn task(id: usize, arg: &'static str, title: &'static str) -> Task {
    Task { id, arg, title }
}
pub const QUIT: usize = 6;
pub const TASKS: [Task; 6] = [
    task(1, "--play-pause", "Play or pause"),
    task(2, "--next", "Next song"),
    task(3, "--previous", "Previous song"),
    task(4, "--like", "Like or unlike this song"),
    task(5, "--mini", "Mini player or full size"),
    task(QUIT, "--quit", "Quit Dialtone"),
];
/// The command this launch was asked to pass on.
pub fn requested() -> Option<usize> {
    std::env::args().skip(1).find_map(|arg| find(&arg))
}
fn find(arg: &str) -> Option<usize> {
    TASKS.iter().find(|t| t.arg == arg).map(|t| t.id)
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> GUID {
    GUID { data1, data2, data3, data4 }
}
const OLE: [u8; 8] = [0xc0, 0, 0, 0, 0, 0, 0, 0x46];
const SHELL_LINK: GUID = guid(0x00021401, 0, 0, OLE);
const ISHELL_LINK: GUID = guid(0x000214f9, 0, 0, OLE);
const LIST: GUID = guid(0x77f10cf0, 0x3db5, 0x4966, [0xb5, 0x20, 0xb7, 0xc5, 0x4f, 0xd3, 0x5e, 0xd6]);
const ILIST: GUID = guid(0x6332debf, 0x87b5, 0x4670, [0x90, 0xc0, 0x5e, 0x57, 0xb4, 0x08, 0xa4, 0x9e]);
const SET: GUID = guid(0x2d3468c1, 0x36a7, 0x43b6, [0xac, 0x24, 0xd3, 0xf0, 0x2f, 0xd9, 0x60, 0x7a]);
const ISET: GUID = guid(0x5632b1a4, 0xe38a, 0x400a, [0x92, 0x8a, 0xd4, 0xcd, 0x63, 0x23, 0x02, 0x95]);
const IARRAY: GUID = guid(0x92ca9dcd, 0x5622, 0x4bba, [0xa8, 0x05, 0x5e, 0x9f, 0x54, 0x1b, 0xd8, 0xc9]);
const ISTORE: GUID = guid(0x886d8eeb, 0x8cf2, 0x4446, [0x8d, 0x02, 0xcd, 0xba, 0x1d, 0xbd, 0xcf, 0x99]);

#[repr(C)]
struct Key(GUID, u32);
const TITLE_KEY: Key = Key(
    guid(0xf29f85e0, 0x4ff9, 0x1068, [0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3, 0xd9]),
    2,
);
/// PROPVARIANT holding a borrowed UTF-16 string (VT_LPWSTR).
#[repr(C)]
struct Text {
    kind: u16,
    reserved: [u16; 3],
    value: *const u16,
    unused: usize,
}

/// One COM reference, released when dropped. Calls name a slot in the interface's method table.
struct Com(*mut c_void);
impl Com {
    fn create(class: &GUID, interface: &GUID) -> Result<Self, i32> {
        let mut out = null_mut();
        check(unsafe {
            CoCreateInstance(class, null_mut(), CLSCTX_INPROC_SERVER, interface, &mut out)
        })?;
        Ok(Self(out))
    }
    fn slot(&self, index: usize) -> *const c_void {
        unsafe { *(*self.0.cast::<*const *const c_void>()).add(index) }
    }
    fn cast(&self, interface: &GUID) -> Result<Self, i32> {
        let mut out = null_mut();
        check(unsafe {
            let call: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                std::mem::transmute(self.slot(0));
            call(self.0, interface, &mut out)
        })?;
        Ok(Self(out))
    }
    fn call(&self, index: usize) -> Result<(), i32> {
        check(unsafe {
            let call: unsafe extern "system" fn(*mut c_void) -> i32 =
                std::mem::transmute(self.slot(index));
            call(self.0)
        })
    }
    /// For methods that take one pointer.
    fn give<T>(&self, index: usize, value: *const T) -> Result<(), i32> {
        check(unsafe {
            let call: unsafe extern "system" fn(*mut c_void, *const T) -> i32 =
                std::mem::transmute(self.slot(index));
            call(self.0, value)
        })
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(self.slot(2));
            release(self.0);
        }
    }
}
fn check(code: i32) -> Result<(), i32> {
    if code < 0 { Err(code) } else { Ok(()) }
}

fn link(exe: &[u16], task: &Task) -> Result<Com, i32> {
    let link = Com::create(&SHELL_LINK, &ISHELL_LINK)?;
    link.give(20, exe.as_ptr())?; // SetPath
    link.give(11, wide(task.arg).as_ptr())?; // SetArguments
    check(unsafe {
        // SetIconLocation. A negative number is a resource ID.
        let call: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32 =
            std::mem::transmute(link.slot(17));
        call(link.0, exe.as_ptr(), -(200 + task.id as i32))
    })?;
    let store = link.cast(&ISTORE)?;
    let title = wide(task.title);
    let value = Text {
        kind: 31,
        reserved: [0; 3],
        value: title.as_ptr(),
        unused: 0,
    };
    check(unsafe {
        // SetValue copies the string.
        let call: unsafe extern "system" fn(*mut c_void, *const Key, *const Text) -> i32 =
            std::mem::transmute(store.slot(6));
        call(store.0, &TITLE_KEY, &value)
    })?;
    store.call(7)?; // Commit
    Ok(link)
}
fn publish(commit: bool) -> Result<(), i32> {
    let exe = std::env::current_exe().map_err(|_| -1)?;
    let exe = wide(&exe.display().to_string());
    let list = Com::create(&LIST, &ILIST)?;
    let mut room = 0u32;
    let mut removed = null_mut();
    check(unsafe {
        // BeginList. Tasks cannot be removed by the user, so the removed items do not matter here.
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut u32,
            *const GUID,
            *mut *mut c_void,
        ) -> i32 = std::mem::transmute(list.slot(4));
        call(list.0, &mut room, &IARRAY, &mut removed)
    })?;
    let _removed = (!removed.is_null()).then(|| Com(removed));
    let set = Com::create(&SET, &ISET)?;
    for task in &TASKS {
        set.give(5, link(&exe, task)?.0)?; // AddObject
    }
    list.give(7, set.cast(&IARRAY)?.0)?; // AddUserTasks
    list.call(if commit { 8 } else { 11 }) // CommitList or AbortList
}
/// Runs on a thread of its own, so a slow shell cannot delay the window.
pub fn register() {
    std::thread::spawn(|| {
        if let Err(code) = apartment(|| publish(true)) {
            tracing::warn!("taskbar menu unavailable: {code:#x}");
        }
    });
}
fn apartment<T>(run: impl FnOnce() -> Result<T, i32>) -> Result<T, i32> {
    unsafe {
        check(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32))?;
        let result = run();
        CoUninitialize();
        result
    }
}
#[test]
fn arguments_match_tasks() {
    for (i, t) in TASKS.iter().enumerate() {
        assert_eq!((t.id, find(t.arg)), (i + 1, Some(i + 1)));
    }
    assert_eq!(find("--background"), None);
}
#[test]
fn taskbar_menu_builds() {
    assert_eq!(std::mem::size_of::<Text>(), 24);
    assert_eq!(apartment(|| publish(false)), Ok(()));
}
