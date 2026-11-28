#![cfg_attr(
    all(windows, feature = "platform-windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod platform;

fn main() {
    platform::run();
}
