//! Windows accent colour and light/dark mode.

use crate::theme::Rgb;
use windows::core::w;
use windows::Win32::System::Registry::*;
use windows::UI::ViewManagement::{UIColorType, UISettings};

/// The user's accent colour, if the system will tell us.
pub fn accent() -> Option<Rgb> {
    if let Ok(ui) = UISettings::new() {
        if let Ok(c) = ui.GetColorValue(UIColorType::Accent) {
            return Some(Rgb(c.R, c.G, c.B));
        }
    }
    // Fallback: HKCU\Software\Microsoft\Windows\DWM\AccentColor is 0xAABBGGRR.
    dword(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor")).map(|v| Rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8))
}

/// `true` when the taskbar / system surfaces are in dark mode (the bar sits next to the taskbar).
pub fn system_is_dark() -> bool {
    dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("SystemUsesLightTheme")) == Some(0)
}
/// `true` when apps (our settings window) should be dark.
pub fn apps_are_dark() -> bool {
    dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("AppsUseLightTheme")) == Some(0)
}

fn dword(subkey: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<u32> {
    unsafe {
        let mut v = 0u32;
        let mut sz = 4u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, subkey, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut sz));
        (r == windows::Win32::Foundation::ERROR_SUCCESS).then_some(v)
    }
}
