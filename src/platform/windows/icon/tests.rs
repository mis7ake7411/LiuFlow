use super::*;
use std::{
    mem::{size_of, zeroed},
    ptr::null,
};

use windows_sys::Win32::{
    Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        GetIconInfo, GetSystemMetrics, ICONINFO, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    },
};

fn expected_system_metrics(size: IconSize) -> (i32, i32) {
    unsafe {
        match size {
            IconSize::Big => (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)),
            IconSize::Small => (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)),
        }
    }
}

fn icon_size(icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> (i32, i32) {
    let mut info = unsafe { zeroed::<ICONINFO>() };
    assert_ne!(unsafe { GetIconInfo(icon, &mut info) }, 0);

    let bitmap = if info.hbmColor != 0 {
        info.hbmColor
    } else {
        info.hbmMask
    };
    let mut details = unsafe { zeroed::<BITMAP>() };
    let copied = unsafe {
        GetObjectW(
            bitmap,
            size_of::<BITMAP>() as i32,
            (&mut details as *mut BITMAP).cast(),
        )
    };
    let size = (
        details.bmWidth,
        if info.hbmColor == 0 {
            details.bmHeight / 2
        } else {
            details.bmHeight
        },
    );
    unsafe {
        if info.hbmColor != 0 {
            DeleteObject(info.hbmColor);
        }
        if info.hbmMask != 0 {
            DeleteObject(info.hbmMask);
        }
    }
    assert_eq!(copied, size_of::<BITMAP>() as i32);
    size
}

#[test]
fn embedded_icons_load_at_system_metrics_for_class_and_tray() {
    let instance = unsafe { GetModuleHandleW(null()) };
    assert_ne!(instance, 0);

    let class_big = load(instance, IconSize::Big).expect("embedded resource 1 should load");
    assert_eq!(
        icon_size(class_big.handle()),
        expected_system_metrics(IconSize::Big)
    );
    let class_small = load(instance, IconSize::Small).expect("embedded resource 1 should load");
    assert_eq!(
        icon_size(class_small.handle()),
        expected_system_metrics(IconSize::Small)
    );

    let tray_icon = load(instance, IconSize::Small).expect("embedded tray icon should load");
    assert_eq!(
        icon_size(tray_icon.handle()),
        expected_system_metrics(IconSize::Small)
    );
}
