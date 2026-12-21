//! Windows' internal energy saver request, also used by G-Helper.
//! Resolve at runtime and verify the result. Never modify plan thresholds.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

pub const UPDATED: u32 = WM_APP + 15;
static STATE: AtomicU8 = AtomicU8::new(0);
pub fn pending() -> bool {
    STATE.load(Ordering::Acquire) == 1
}
pub fn failed() -> bool {
    STATE.load(Ordering::Acquire) == 2
}

unsafe fn request(on: bool) -> bool {
    type Publish = unsafe extern "system" fn(u64, *const (), *const u32, u32, *const ()) -> i32;
    let Some(proc) = GetProcAddress(
        GetModuleHandleW(w!("ntdll.dll")),
        c"RtlPublishWnfStateData".as_ptr().cast(),
    ) else {
        return false;
    };
    let publish: Publish = std::mem::transmute(proc);
    let value = if on { 1 } else { 2 };
    publish(0x41c6013da3bc3075, null(), &value, 4, null()) >= 0
}
pub fn status(fallback: bool) -> bool {
    use windows_sys::Win32::System::Registry::*;
    let mut value = 0u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("System\\CurrentControlSet\\Control\\Power"),
            w!("EnergySaverState"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut 4,
        )
    };
    match (result, value) {
        (0, 1) => true,
        (0, 2) => false,
        _ => fallback,
    }
}
fn active() -> Option<bool> {
    network::battery().map(|b| b.saver)
}
fn change(on: bool) -> bool {
    if active() == Some(on) {
        return true;
    }
    if active().is_none() || !unsafe { request(on) } {
        return false;
    }
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if active() == Some(on) {
            return true;
        }
    }
    false
}
pub fn set(on: bool) {
    if STATE.swap(1, Ordering::AcqRel) == 1 {
        return;
    }
    let root = ROOT.get() as isize;
    std::thread::spawn(move || {
        STATE.store(if change(on) { 0 } else { 2 }, Ordering::Release);
        unsafe {
            PostMessageW(root as HWND, UPDATED, 0, 0);
        }
    });
}
#[test]
#[ignore = "Temporarily toggles energy saver and restores its original state"]
fn live_saver_roundtrip() {
    let old = active().unwrap();
    println!("initial={old}");
    let changed = change(!old);
    println!("changed={changed} state={:?}", active());
    let sent = unsafe { request(old) };
    std::thread::sleep(Duration::from_millis(1300));
    println!("restored={:?}", active());
    assert_eq!(active(), Some(old));
    assert!(sent && changed);
}
