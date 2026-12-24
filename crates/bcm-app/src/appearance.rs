// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads the accent color and whether Mica may be used. Never changes a Windows setting.

use gpui::{App, Hsla, Window};
use gpui_component::Theme;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegGetValueW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR, Result, w};

/// First build that supports `DWMWA_SYSTEMBACKDROP_TYPE`.
const MICA_MIN_BUILD: u32 = 22_621;

/// The accent color as RRGGBB, in the shades Windows uses on light and dark backgrounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    light: u32,
    dark: u32,
}

impl Accent {
    fn read() -> Result<Self> {
        let settings = UISettings::new()?;
        let color = |kind| -> Result<u32> {
            let color = settings.GetColorValue(kind)?;
            Ok(u32::from_be_bytes([0, color.R, color.G, color.B]))
        };
        Ok(Self {
            light: color(UIColorType::AccentDark1)?,
            dark: color(UIColorType::AccentLight2)?,
        })
    }

    pub fn color(self, dark: bool) -> Hsla {
        gpui::rgb(if dark { self.dark } else { self.light }).into()
    }
}

/// Everything in Windows that decides how the window looks, apart from the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conditions {
    pub accent: Option<Accent>,
    pub build: u32,
    pub transparency: bool,
    pub high_contrast: bool,
    pub battery_saver: bool,
}

impl Conditions {
    pub fn read() -> Self {
        let build = read_string(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
        );
        Self {
            accent: Accent::read().ok(),
            build: build.and_then(|text| text.parse().ok()).unwrap_or(0),
            transparency: transparency_enabled(),
            high_contrast: high_contrast_on(),
            battery_saver: battery_saver_on(),
        }
    }

    pub fn allow_mica(self) -> bool {
        self.build >= MICA_MIN_BUILD
            && self.transparency
            && !self.high_contrast
            && !self.battery_saver
    }
}

/// The grays of Windows 11. The library's own dark theme is almost black.
pub fn use_windows_colors(dark: bool, cx: &mut App) {
    let color = |rgb: u32| -> Hsla { gpui::rgb(rgb).into() };
    let (back, base, raised, line, hover) = match dark {
        true => (0x27_2727, 0x20_2020, 0x2c_2c2c, 0x3d_3d3d, 0x38_3838),
        false => (0xff_ffff, 0xf3_f3f3, 0xfc_fcfc, 0xe0_e0e0, 0xf0_f0f0),
    };
    Theme::update(cx, |theme| {
        theme.background = color(back);
        theme.secondary = color(base);
        theme.popover = color(raised);
        theme.border = color(line);
        theme.input = color(line);
        theme.list_hover = color(hover);
    });
}

/// Matches the title bar and Mica to the app theme. GPUI follows only the Windows theme.
pub fn set_dark_frame(window: &Window, dark: bool) -> std::result::Result<(), String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("not a Win32 window".to_owned());
    };
    set_dark(HWND(handle.hwnd.get() as *mut _), dark).map_err(|e| e.message())
}

fn set_dark(window: HWND, dark: bool) -> Result<()> {
    let value = BOOL::from(dark);
    // SAFETY: the attribute takes a BOOL, and the size passed is its size.
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const value).cast(),
            size_of::<BOOL>() as u32,
        )
    }
}

fn high_contrast_on() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is the structure this query fills, with its size set.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    // Do not free `lpszDefaultScheme`. The documentation asks for LocalFree, but Windows 11
    // returns the same buffer on every call, so freeing it damages the heap.
    result.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}

fn battery_saver_on() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid out pointer.
    let result = unsafe { GetSystemPowerStatus(&mut status) };
    result.is_ok() && status.SystemStatusFlag == 1
}

fn transparency_enabled() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the buffer is a u32 and `size` states its length. The flag allows only DWORDs.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value != 0
}

fn read_string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 64];
    let mut size = size_of_val(&buffer) as u32;
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: `size` is the byte length of `buffer`, and the strings are static.
    let status = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let text = buffer.split(|unit| *unit == 0).next()?;
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_single_condition_turns_mica_off() {
        let good = Conditions {
            accent: None,
            build: MICA_MIN_BUILD,
            transparency: true,
            high_contrast: false,
            battery_saver: false,
        };
        assert!(good.allow_mica());
        for bad in [
            Conditions {
                build: 19_045,
                ..good
            },
            Conditions {
                transparency: false,
                ..good
            },
            Conditions {
                high_contrast: true,
                ..good
            },
            Conditions {
                battery_saver: true,
                ..good
            },
        ] {
            assert!(!bad.allow_mica(), "{bad:?}");
        }
    }

    // Windows ends the process if the heap was damaged.
    #[test]
    fn reading_repeatedly_leaves_the_heap_intact() {
        for _ in 0..200 {
            Conditions::read();
            drop(vec![vec![1u8; 24]; 64]);
        }
    }

    #[test]
    fn accent_colors_are_read() {
        let accent = Accent::read().unwrap();
        assert!(accent.light <= 0xff_ffff && accent.dark <= 0xff_ffff);
    }

    #[test]
    fn this_computer_reports_a_windows_build() {
        assert!(Conditions::read().build >= 19_045);
    }
}
