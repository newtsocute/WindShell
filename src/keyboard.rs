use super::*;
use windows_sys::Win32::Globalization::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList};

pub const TIMER: usize = 28;
pub const LIMIT: usize = 6;

#[derive(Default)]
pub struct Layout {
    pub id: isize,
    pub code: String,
    pub name: String,
    pub detail: String,
}
#[derive(Default)]
pub struct Picker {
    pub items: Vec<Layout>,
    pub selected: usize,
    pub first: usize,
    target: HWND,
    thread: u32,
}
thread_local! {
 static LAST:Cell<HWND>=const{Cell::new(null_mut())};
 static CURRENT:Cell<isize>=const{Cell::new(0)};
 pub static PICKER:RefCell<Picker>=RefCell::new(Picker::default());
}
fn locale(id: isize, kind: u32) -> String {
    let mut buf = [0; 128];
    let len =
        unsafe { GetLocaleInfoW(id as u32 & 0xffff, kind, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..(len - 1).max(0) as usize])
}
fn code(id: isize) -> String {
    match id & 0x3ff {
        0x19 => "РУС".into(),
        9 => "ENG".into(),
        _ => {
            let short = locale(id, LOCALE_SABBREVLANGNAME);
            if short.is_empty() {
                "—".into()
            } else {
                short
            }
        }
    }
}
pub fn current() -> isize {
    CURRENT.get()
}
pub fn indicator() -> String {
    code(CURRENT.get())
}

fn describe(id: isize) -> Layout {
    let ru = config().language.is_ru();
    let mut name = locale(
        id,
        if ru {
            LOCALE_SLOCALIZEDDISPLAYNAME
        } else {
            LOCALE_SENGLISHDISPLAYNAME
        },
    );
    if id as u16 == 0x419 {
        name = if ru { "Русский" } else { "Russian" }.into();
    }
    if name.is_empty() {
        name = format!("HKL {:08X}", id as u32);
    }
    let detail = match (id as u32 & 0xffff, ru) {
        (0x419, true) => "Русская".into(),
        (0x419, false) => "Russian".into(),
        (0x409, true) => "США".into(),
        (0x409, false) => "US".into(),
        _ => locale(id, LOCALE_SNATIVELANGNAME),
    };
    Layout {
        id,
        code: code(id),
        name,
        detail,
    }
}
pub unsafe fn refresh() -> bool {
    let h = GetForegroundWindow();
    let thread = GetWindowThreadProcessId(h, null_mut());
    if thread == 0 {
        return false;
    }
    if thread == windows_sys::Win32::System::Threading::GetCurrentThreadId() {
        return false;
    }
    LAST.set(h);
    let id = GetKeyboardLayout(thread) as isize;
    id != 0 && CURRENT.replace(id) != id
}
pub unsafe fn open(mut target: HWND) {
    // When switching directly between Windbar panels, preserve the external app.
    if GetWindowThreadProcessId(target, null_mut())
        == windows_sys::Win32::System::Threading::GetCurrentThreadId()
        && IsWindow(LAST.get()) != 0
    {
        target = LAST.get();
    }
    let thread = GetWindowThreadProcessId(target, null_mut());
    let active = GetKeyboardLayout(thread) as isize;
    let count = GetKeyboardLayoutList(0, null_mut());
    let mut ids = vec![null_mut(); count.max(0) as usize];
    if count > 0 {
        let n = GetKeyboardLayoutList(count, ids.as_mut_ptr());
        ids.truncate(n.max(0) as usize);
    }
    populate(
        target,
        thread,
        active,
        ids.into_iter().map(|id| id as isize),
    );
}

#[cfg(test)]
pub fn sample_layouts() {
    populate(
        null_mut(),
        0,
        0x04190419,
        [0x04190419, 0x04090409].into_iter(),
    );
}

fn populate(target: HWND, thread: u32, active: isize, ids: impl Iterator<Item = isize>) {
    let mut items: Vec<_> = ids.map(describe).collect();
    for i in 0..items.len() {
        let id = items[i].id;
        if items.iter().any(|e| e.id != id && e.id as u16 == id as u16) {
            items[i].detail.push_str(&format!(" · {:08X}", id as u32));
        }
    }
    if items.is_empty() && active != 0 {
        items.push(describe(active));
    }
    let selected = items
        .iter()
        .position(|e| e.id == active)
        .unwrap_or_default();
    PICKER.replace(Picker {
        target,
        thread,
        items,
        selected,
        first: selected.saturating_sub(LIMIT - 1),
    });
    CURRENT.set(active);
}
pub fn height() -> i32 {
    PICKER.with_borrow(|p| 98 + 56 * p.items.len().min(LIMIT) as i32)
}
pub unsafe fn choose(index: usize) {
    let selection =
        PICKER.with_borrow(|p| p.items.get(index).map(|item| (p.target, p.thread, item.id)));
    let Some((target, thread, id)) = selection else {
        return;
    };
    hide_popup(false);
    // Return input to the original app before changing its focused control's layout.
    if thread == 0 || GetWindowThreadProcessId(target, null_mut()) != thread {
        return;
    }
    SetForegroundWindow(target);
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as _,
        ..Default::default()
    };
    let focus = if GetGUIThreadInfo(thread, &mut info) != 0 && !info.hwndFocus.is_null() {
        info.hwndFocus
    } else {
        target
    };
    PostMessageW(focus, WM_INPUTLANGCHANGEREQUEST, 0, id);
}
pub unsafe fn navigate(h: HWND, key: usize) {
    if key == 13 {
        choose(PICKER.with_borrow(|p| p.selected));
        return;
    }
    let direction = match key {
        38 => -1,
        40 => 1,
        _ => return,
    };
    PICKER.with_borrow_mut(|p| {
        p.selected = p
            .selected
            .saturating_add_signed(direction)
            .min(p.items.len().saturating_sub(1));
        p.first = p
            .first
            .clamp(p.selected.saturating_sub(LIMIT - 1), p.selected);
        quick::MODEL.with_borrow_mut(|m| m.hover = Some(quick::Action::Layout(p.selected)));
    });
    InvalidateRect(h, null(), 0);
}

#[test]
fn language_codes() {
    assert_eq!(code(0x04090409), "ENG");
    assert_eq!(code(0x04190419), "РУС");
}

#[test]
#[ignore = "Checks layout switching on an isolated Win32 test control"]
fn live_keyboard() {
    unsafe {
        let original = GetKeyboardLayout(0);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("EDIT"),
            w!("Windbar keyboard test"),
            WS_POPUP | WS_VISIBLE,
            20,
            80,
            240,
            40,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!window.is_null());
        SetForegroundWindow(window);
        SetFocus(window);
        open(window);
        let (target, index, other) = PICKER.with_borrow(|p| {
            let (index, other) = p
                .items
                .iter()
                .enumerate()
                .find(|(_, e)| e.id != original as isize)
                .expect("Need two layouts");
            (p.target, index, other.id)
        });
        assert_eq!(window, target);
        choose(index);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
        let after = GetKeyboardLayout(0);
        ActivateKeyboardLayout(original, 0);
        DestroyWindow(window);
        assert_eq!(after as isize, other);
        assert_eq!(GetKeyboardLayout(0), original);
    }
}
