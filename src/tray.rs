//! Render Explorer's hidden notification area inside a Windbar popup.
//! Use the hidden composition bridge directly so Explorer never shows a flyout.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use windows::{
    core::Interface,
    Storage::Streams::*,
    Win32::{
        System::{Com::*, Variant::VARIANT, WinRT::*},
        UI::Accessibility::*,
    },
};
use windows_sys::Win32::System::Registry::*;

pub const UPDATED: u32 = WM_APP + 16;
pub const WIDTH: i32 = 216;

// The application owning a tray icon can take focus while showing its menu.
// During this handoff WM_ACTIVATE alone doesn't mean the user clicked away.
pub const MENU_TIMER: usize = 17;
#[derive(Clone, Copy)]
struct Menu {
    owner: HWND,
    started: Instant,
    previous: HWND,
    anchor: Option<POINT>,
}
thread_local! {static MENU:Cell<Option<Menu>>=const{Cell::new(None)};}
pub unsafe fn begin_menu(h: HWND, l: LPARAM) {
    let mut point = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    let anchor = (ClientToScreen(h, &mut point) != 0
        && IsWindowVisible(FindWindowW(w!("#32768"), null())) == 0)
        .then_some(point);
    if SetTimer(h, MENU_TIMER, 40, None) != 0 {
        MENU.set(Some(Menu {
            owner: h,
            started: Instant::now(),
            previous: null_mut(),
            anchor,
        }));
    }
}
pub fn menu_pending(h: HWND) -> bool {
    MENU.get().is_some_and(|m| m.owner == h)
}
pub unsafe fn end_menu(h: HWND) {
    KillTimer(h, MENU_TIMER);
    MENU.set(None);
}
// UI Automation may anchor a Win32 menu to the hidden Explorer icon.
unsafe fn place_menu(owner: HWND, pt: POINT) -> bool {
    let menu = FindWindowW(w!("#32768"), null());
    let mut bounds = RECT::default();
    if owner.is_null()
        || menu.is_null()
        || IsWindowVisible(menu) == 0
        || GetWindowThreadProcessId(owner, null_mut()) != GetWindowThreadProcessId(menu, null_mut())
        || GetWindowRect(menu, &mut bounds) == 0
    {
        return false;
    }
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0 {
        return false;
    }
    let area = monitor.rcWork;
    let x = (pt.x + 2)
        .min(area.right - (bounds.right - bounds.left))
        .max(area.left);
    let y = (pt.y + 2)
        .min(area.bottom - (bounds.bottom - bounds.top))
        .max(area.top);
    SetWindowPos(
        menu,
        null_mut(),
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
    ) != 0
}
pub unsafe fn watch_menu(h: HWND) {
    let Some(mut state) = MENU.get() else {
        return;
    };
    let elapsed = state.started.elapsed();
    let foreground = GetForegroundWindow();
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let in_menu = GetGUIThreadInfo(0, &mut info) != 0
        && info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE) != 0;
    if in_menu {
        if elapsed < Duration::from_secs(1)
            && state
                .anchor
                .is_some_and(|pt| place_menu(info.hwndMenuOwner, pt))
        {
            state.anchor = None;
        }
        state.previous = null_mut();
        MENU.set(Some(state));
        return;
    }
    let mut pt = POINT::default();
    let outside = GetCursorPos(&mut pt) != 0 && GetAncestor(WindowFromPoint(pt), GA_ROOT) != h;
    let down = |key: u16| GetAsyncKeyState(key as i32) < 0;
    if (outside && (down(VK_LBUTTON) || down(VK_RBUTTON) || down(VK_MBUTTON)))
        || down(VK_TAB) && down(VK_MENU)
    {
        end_menu(h);
        hide_popup(false);
        return;
    }
    if elapsed < Duration::from_millis(800) {
        return;
    }
    if foreground == h {
        end_menu(h);
    } else if state.previous.is_null() {
        state.previous = foreground;
        MENU.set(Some(state));
    } else if state.previous != foreground || down(VK_ESCAPE) {
        end_menu(h);
        hide_popup(false);
    }
}

pub struct Icon {
    id: Vec<i32>,
    pub name: String,
    pub image: Option<Arc<[u8]>>,
}
static BUSY: AtomicBool = AtomicBool::new(false);
static NEXT: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
thread_local! {pub static ICONS:RefCell<Vec<Icon>>=const{RefCell::new(Vec::new())};}
pub fn height() -> i32 {
    16 + 40 * ICONS.with_borrow(|v| v.len().max(1).div_ceil(5) as i32)
}

unsafe fn buttons() -> Option<IUIAutomationElementArray> {
    let top = FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), null());
    if top.is_null() {
        return None;
    }
    let child = FindWindowExW(
        top,
        null_mut(),
        w!("Windows.UI.Composition.DesktopWindowContentBridge"),
        null(),
    );
    if child.is_null() {
        return None;
    }
    let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let root = api
        .ElementFromHandle(windows::Win32::Foundation::HWND(child))
        .ok()?;
    let condition = api
        .CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from("NotifyItemIcon"))
        .ok()?;
    root.FindAll(TreeScope_Descendants, &condition).ok()
}
fn decode(bytes: &[u8]) -> Option<Arc<[u8]>> {
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&stream).ok()?;
    writer.WriteBytes(bytes).ok()?;
    writer.StoreAsync().ok()?.join().ok()?;
    writer.DetachStream().ok()?;
    stream.Seek(0).ok()?;
    let decoder = windows::Graphics::Imaging::BitmapDecoder::CreateAsync(&stream)
        .ok()?
        .join()
        .ok()?;
    if decoder.PixelWidth().ok()? > 512 || decoder.PixelHeight().ok()? > 512 {
        return None;
    }
    notifications::pixels(decoder, notifications::SIDE).ok()?
}
unsafe fn snapshots() -> Vec<(String, String, Vec<u8>)> {
    let mut key = null_mut();
    if RegOpenKeyExW(
        HKEY_CURRENT_USER,
        w!("Control Panel\\NotifyIconSettings"),
        0,
        KEY_READ,
        &mut key,
    ) != 0
    {
        return vec![];
    }
    let mut result = vec![];
    let mut data = vec![0u8; 65536];
    for index in 0..4096 {
        let mut sub = [0; 128];
        if RegEnumKeyExW(
            key,
            index,
            sub.as_mut_ptr(),
            &mut 128,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        ) != 0
        {
            break;
        }
        let read = |field| {
            let mut words = [0u16; 512];
            let mut len = 1024;
            if RegGetValueW(
                key,
                sub.as_ptr(),
                field,
                RRF_RT_REG_SZ,
                null_mut(),
                words.as_mut_ptr().cast(),
                &mut len,
            ) != 0
            {
                return String::new();
            }
            String::from_utf16_lossy(&words[..(len as usize / 2).saturating_sub(1)]).to_lowercase()
        };
        let tip = read(w!("InitialTooltip"));
        let exe = read(w!("ExecutablePath"));
        let stem = std::path::Path::new(&exe)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let mut len = data.len() as u32;
        if RegGetValueW(
            key,
            sub.as_ptr(),
            w!("IconSnapshot"),
            RRF_RT_REG_BINARY,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut len,
        ) == 0
        {
            result.push((tip, stem.to_string(), data[..len as usize].to_vec()))
        }
    }
    RegCloseKey(key);
    result
}
fn score(name: &str, tip: &str, exe: &str) -> usize {
    if !name.is_empty() && name == tip {
        return 10000;
    }
    let alias = match exe {
        "phoneexperiencehost" => &["связь с телефоном", "phone link"][..],
        "securityhealthsystray" => &["безопасность windows", "windows security"],
        _ => &[],
    };
    if alias.iter().any(|a| name.starts_with(a)) {
        return 999;
    }
    if exe.len() >= 4 && name.split_whitespace().collect::<String>().starts_with(exe) {
        return 900;
    }
    let line = tip.lines().next().unwrap_or("").trim();
    if line.len() >= 3 && name.starts_with(line) {
        return 1000 + line.len();
    }
    if exe.len() >= 3 && name.contains(exe) {
        return exe.len();
    }
    0
}
// Names can repeat or be empty. Check UIA identity before dispatching a click.
unsafe fn identity(e: &IUIAutomationElement) -> Option<Vec<i32>> {
    use windows::Win32::System::Ole::*;
    let array = e.GetRuntimeId().ok()?;
    if array.is_null() {
        return None;
    }
    let result = (|| {
        if SafeArrayGetDim(array) != 1 || SafeArrayGetElemsize(array) != 4 {
            return None;
        }
        let last = SafeArrayGetUBound(array, 1).ok()?;
        if !(0..128).contains(&last) {
            return None;
        }
        let mut id = vec![0i32; last as usize + 1];
        for i in 0..=last {
            SafeArrayGetElement(array, &i, (&mut id[i as usize] as *mut i32).cast()).ok()?;
        }
        Some(id)
    })();
    let _ = SafeArrayDestroy(array);
    result
}
unsafe fn collect() -> Option<Vec<Icon>> {
    let list = buttons()?;
    let images = snapshots();
    let mut icons = vec![];
    for index in 0..list.Length().ok()? {
        let e = list.GetElement(index).ok()?;
        let name = e.CurrentName().ok()?.to_string();
        let label = name.trim().to_lowercase();
        let image = images
            .iter()
            .map(|(tip, exe, data)| (score(&label, tip, exe), data))
            .filter(|(s, _)| *s > 0)
            .max_by_key(|(s, _)| *s)
            .and_then(|(_, data)| decode(data));
        icons.push(Icon {
            id: identity(&e)?,
            name,
            image,
        });
    }
    Some(icons)
}
pub fn refresh() {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let root = ROOT.get() as isize;
    std::thread::spawn(move || unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_ok() {
            *NEXT.lock().unwrap() = collect().unwrap_or_default();
            RoUninitialize();
            PostMessageW(root as HWND, UPDATED, 0, 0);
        }
        BUSY.store(false, Ordering::Release);
    });
}
pub unsafe fn updated() {
    let old = height();
    ICONS.with_borrow_mut(|v| *v = std::mem::take(&mut *NEXT.lock().unwrap()));
    if let Some((h, Item::Tray)) = popup() {
        quick::MODEL.with_borrow_mut(|m| m.hits.clear());
        if height() != old {
            let dpi = GetDpiForWindow(h);
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                px(WIDTH, dpi),
                px(height(), dpi),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let phase = POP.with_borrow(|p| p.as_ref().map_or(1., |p| p.phase));
            slide_widget(h, phase);
        }
        InvalidateRect(h, null(), 0);
    }
}
pub fn invoke(index: usize, context: bool) {
    let Some(id) = ICONS.with_borrow(|v| v.get(index).map(|i| i.id.clone())) else {
        return;
    };
    std::thread::spawn(move || unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
            return;
        }
        if let Some(e) = buttons()
            .and_then(|a| a.GetElement(index as i32).ok())
            .filter(|e| identity(e).as_ref() == Some(&id))
        {
            if context {
                let _ = e
                    .cast::<IUIAutomationElement3>()
                    .and_then(|e| e.ShowContextMenu());
            } else {
                let _ = e
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke());
            }
        }
        RoUninitialize();
    });
}
#[test]
#[ignore = "Requires Explorer with hidden icons"]
fn live_tray() {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok().unwrap();
        let icons = collect().unwrap();
        println!(
            "icons={} decoded={}",
            icons.len(),
            icons.iter().filter(|i| i.image.is_some()).count()
        );
        let list = buttons().unwrap();
        for (index, i) in icons.iter().enumerate() {
            assert_eq!(
                identity(&list.GetElement(index as i32).unwrap()).as_ref(),
                Some(&i.id)
            );
        }
        drop(list);
        RoUninitialize();
        assert!(!icons.is_empty());
    }
}
#[test]
fn match_icons() {
    assert!(score("amd install manager", "", "amdinstallmanager") > 0);
    assert!(score("app", "app", "") > score("app", "", "app"));
    assert_eq!(score("", "", ""), 0);
    assert_eq!(score("unrelated", "", "app"), 0);
}

#[cfg(test)]
pub unsafe fn security_icon() -> Option<i32> {
    let icons = collect()?;
    icons
        .iter()
        .position(|i| {
            i.name.starts_with("Безопасность Windows") || i.name.starts_with("Windows Security")
        })
        .map(|i| i as i32)
}
