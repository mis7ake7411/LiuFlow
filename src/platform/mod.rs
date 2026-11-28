#[cfg(all(windows, feature = "platform-windows"))]
mod windows;

#[cfg(all(windows, feature = "platform-windows"))]
pub use windows::run;

#[cfg(not(all(windows, feature = "platform-windows")))]
pub fn run() {
    eprintln!("LiuFlow 的桌面輸入層目前僅支援啟用 Windows 平台功能的建置。");
}
