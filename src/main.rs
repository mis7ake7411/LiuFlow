#![cfg_attr(
    all(windows, feature = "platform-windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod platform;

#[cfg(windows)]
mod icon_resource {
    const DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/windows-icon.bin"));
    #[unsafe(link_section = ".rsrc$02")]
    static IMAGES: [u8; DATA.len()] =
        *include_bytes!(concat!(env!("OUT_DIR"), "/windows-icon.bin"));

    core::arch::global_asm!(
        include_str!(concat!(env!("OUT_DIR"), "/windows-icon.s")),
        payload = sym IMAGES,
    );
}

fn main() {
    platform::run();
}
