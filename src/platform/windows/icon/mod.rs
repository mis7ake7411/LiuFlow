use windows_sys::Win32::{
    Foundation::{GetLastError, HINSTANCE},
    UI::WindowsAndMessaging::{
        DestroyIcon, GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    },
};

const ICON_RESOURCE_ID: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum IconSize {
    Big,
    Small,
}

pub(super) fn system_icon_metrics(size: IconSize) -> (i32, i32) {
    match size {
        IconSize::Big => unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)) },
        IconSize::Small => unsafe {
            (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON))
        },
    }
}

pub(super) struct OwnedIcon(HICON);

impl OwnedIcon {
    pub(super) fn handle(&self) -> HICON {
        self.0
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DestroyIcon(self.0) };
        }
    }
}

pub(super) fn load(instance: HINSTANCE, size: IconSize) -> Result<OwnedIcon, u32> {
    let (width, height) = system_icon_metrics(size);
    let icon = unsafe {
        LoadImageW(
            instance,
            ICON_RESOURCE_ID as *const u16,
            IMAGE_ICON,
            width,
            height,
            LR_DEFAULTCOLOR,
        )
    };
    if icon == 0 {
        return Err(unsafe { GetLastError() });
    }
    Ok(OwnedIcon(icon as HICON))
}

#[cfg(test)]
mod tests;
