// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Reads the accent color and whether the window may be see-through. Never changes a Windows setting.

use std::ffi::c_void;

use apilage_core::settings::Backdrop;
use gpui::{App, Hsla, Window, WindowBackgroundAppearance};
use gpui_component::Theme;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegGetValueW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR, Result, s, w};

/// First build that supports `DWMWA_SYSTEMBACKDROP_TYPE`. Older versions of Windows get solid
/// colors, because their blur makes windows hard to move.
const GLASS_MIN_BUILD: u32 = 22_621;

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
    /// "Animation effects" in the settings of Windows.
    pub animations: bool,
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
            animations: animations_on(),
        }
    }

    /// Whether anything in the window may move.
    pub fn allow_motion(self) -> bool {
        self.animations && !self.battery_saver
    }

    /// Why nothing may shine through, in words for the settings.
    pub fn why_solid(self) -> Option<&'static str> {
        if self.build < GLASS_MIN_BUILD {
            Some("This version of Windows cannot do this.")
        } else if self.high_contrast {
            Some("High contrast is on in Windows, so the window stays solid.")
        } else if !self.transparency {
            Some("Transparency effects are off in Windows, so the window stays solid.")
        } else if self.battery_saver {
            Some("The battery saver is on, so the window stays solid.")
        } else {
            None
        }
    }

    pub fn allow_glass(self) -> bool {
        self.why_solid().is_none()
    }
}

/// The colors of the window, with alpha where something shines through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Behind everything.
    pub window: u32,
    /// The file list, the path and the open tab, on top of `window`.
    pub sheet: u32,
    /// Tiles and rows of settings, on top of a sheet or a dialog.
    pub card: u32,
    pub line: u32,
    pub hover: u32,
    /// The edge of text fields, which has to be found easily.
    pub field: u32,
    pub text: u32,
    pub quiet: u32,
}

/// The same amount of all three colors, solid.
const fn gray(level: u32) -> u32 {
    (level * 0x01_01_01) << 8 | 0xff
}

/// Around the files it is a little darker than behind them.
const fn frame(shade: u32) -> u32 {
    shade * 7 / 10
}

impl Palette {
    /// `shade` is the gray behind the files in the dark theme, up to 255. `clear` is how much shines through, in percent. `None` is a solid window.
    pub fn new(dark: bool, shade: u32, clear: Option<u32>, clear_list: bool) -> Self {
        let Some(clear) = clear else {
            return match dark {
                true => Self {
                    window: gray(frame(shade)),
                    sheet: gray(shade),
                    card: 0xff_ff_ff_0b,
                    line: gray(shade + 22),
                    hover: 0xff_ff_ff_12,
                    field: 0x75_75_75_ff,
                    text: 0xfa_fa_fa_ff,
                    quiet: 0xb4_b4_b4_ff,
                },
                false => Self {
                    window: 0xf3_f3_f3_ff,
                    sheet: 0xff_ff_ff_ff,
                    card: 0x00_00_00_07,
                    line: 0xe0_e0_e0_ff,
                    hover: 0x00_00_00_0e,
                    field: 0x8a_8a_8a_ff,
                    text: 0x0a_0a_0a_ff,
                    quiet: 0x5c_5c_5c_ff,
                },
            };
        };
        // Even the clearest window keeps some color of its own.
        let tint = (255. * (1. - 0.6 * clear.min(100) as f32 / 100.)) as u32;
        match dark {
            true => Self {
                window: gray(frame(shade)) & 0xff_ff_ff_00 | tint,
                // Darkens a bright picture behind the files a second time.
                sheet: if clear_list {
                    gray(shade) & 0xff_ff_ff_00 | 0x73
                } else {
                    gray(shade)
                },
                card: 0xff_ff_ff_12,
                line: 0xff_ff_ff_24,
                hover: 0xff_ff_ff_18,
                field: 0xff_ff_ff_70,
                text: 0xff_ff_ff_ff,
                quiet: 0xd6_d6_d6_ff,
            },
            false => Self {
                window: 0xf3_f3_f3_00 | tint,
                sheet: if clear_list {
                    0xff_ff_ff_66
                } else {
                    0xff_ff_ff_ff
                },
                card: 0xff_ff_ff_66,
                line: 0x00_00_00_22,
                hover: 0x00_00_00_12,
                field: 0x00_00_00_70,
                text: 0x0a_0a_0a_ff,
                quiet: 0x40_40_40_ff,
            },
        }
    }

    /// The library's own dark theme is almost black.
    pub fn apply(self, dark: bool, shade: u32, cx: &mut App) {
        let color = |rgba: u32| -> Hsla { gpui::rgba(rgba).into() };
        // Dialogs and menus stay solid, so that they are easy to read over anything.
        let (back, base, raised) = match dark {
            true => (gray(shade + 4), gray(frame(shade)), gray(shade + 9)),
            false => (0xff_ff_ff_ff, 0xf3_f3_f3_ff, 0xfc_fc_fc_ff),
        };
        Theme::update(cx, |theme| {
            theme.background = color(back);
            theme.secondary = color(base);
            theme.popover = color(raised);
            theme.border = color(self.line);
            theme.input = color(self.field);
            theme.list_hover = color(self.hover);
            theme.foreground = color(self.text);
            theme.muted_foreground = color(self.quiet);
        });
    }
}

/// Changes what Windows draws behind the window.
/// `base` is the color of the window without any glass, as RRGGBBAA.
pub fn set_backdrop(window: &mut Window, backdrop: Backdrop, base: u32) {
    // Mica and Acrylic are switched on in different ways, so the other one has to go first.
    window.set_background_appearance(WindowBackgroundAppearance::Opaque);
    if let Err(error) = remove_backdrop(window) {
        tracing::warn!("backdrop: {error}");
    }
    match backdrop {
        Backdrop::Acrylic => {
            // GPUI has to know that the window is clear. It asks Windows for black, though.
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
            if let Err(error) = set_acrylic(window, base) {
                tracing::warn!("acrylic: {error}");
            }
        }
        Backdrop::Clear => {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        }
        Backdrop::Mica => {
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
        }
        // The wallpaper is drawn in the window, so Windows sees a solid window.
        Backdrop::Solid | Backdrop::Wallpaper => {}
    }
}

fn remove_backdrop(window: &Window) -> std::result::Result<(), String> {
    let kind = DWMSBT_NONE;
    // SAFETY: the attribute takes this type, and the size passed is its size.
    let result = unsafe {
        DwmSetWindowAttribute(
            handle_of(window)?,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const kind).cast(),
            size_of_val(&kind) as u32,
        )
    };
    result.map_err(|e| e.message())
}

pub fn handle_of(window: &Window) -> std::result::Result<HWND, String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        _ => Err("not a Win32 window".to_owned()),
    }
}

/// `ACCENT_POLICY`. Microsoft does not document this structure or its function.
#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    /// AABBGGRR.
    color: u32,
    animation: u32,
}

/// `WINDOWCOMPOSITIONATTRIBDATA`.
#[repr(C)]
struct Attribute {
    kind: u32,
    data: *mut c_void,
    size: usize,
}

/// Asks Windows to blur what is behind the window. Where Windows does not blur, it shows
/// `base` as a solid color, so that has to be the color of the theme.
fn set_acrylic(window: &Window, base: u32) -> std::result::Result<(), String> {
    const ACCENT_POLICY: u32 = 19;
    const ACRYLIC_BLUR_BEHIND: u32 = 4;
    let handle = handle_of(window)?;
    let [red, green, blue, _] = base.to_be_bytes();
    let mut policy = AccentPolicy {
        state: ACRYLIC_BLUR_BEHIND,
        flags: 0,
        // The least alpha that Windows accepts. The program adds its color itself.
        color: u32::from_be_bytes([1, blue, green, red]),
        animation: 0,
    };
    let mut attribute = Attribute {
        kind: ACCENT_POLICY,
        data: (&raw mut policy).cast(),
        size: size_of::<AccentPolicy>(),
    };
    // SAFETY: user32 is loaded in every program with a window, and stays loaded. The function
    // has had this signature since Windows 10, GPUI uses the same one, and both structures live
    // longer than the call.
    let done = unsafe {
        let module = GetModuleHandleW(w!("user32.dll")).map_err(|e| e.message())?;
        let function = GetProcAddress(module, s!("SetWindowCompositionAttribute"))
            .ok_or("this Windows has no SetWindowCompositionAttribute")?;
        let function: unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL =
            std::mem::transmute(function);
        function(handle, &raw mut attribute)
    };
    done.as_bool()
        .then_some(())
        .ok_or_else(|| "Windows refused".to_owned())
}

/// Matches the title bar and Mica to the app theme. GPUI follows only the Windows theme.
pub fn set_dark_frame(window: &Window, dark: bool) -> std::result::Result<(), String> {
    set_dark(handle_of(window)?, dark).map_err(|e| e.message())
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

// Tests see the final state at once, whatever this computer has set, unless they want to see
// something move.
#[cfg(test)]
thread_local! {
    pub static MOTION_IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn animations_on() -> bool {
    MOTION_IN_TESTS.get()
}

#[cfg(not(test))]
fn animations_on() -> bool {
    let mut on = BOOL::from(true);
    // SAFETY: this query writes one BOOL, and `on` is one.
    let result = unsafe {
        SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    result.is_err() || on.as_bool()
}

fn battery_saver_on() -> bool {
    if cfg!(test) {
        return false;
    }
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
    use apilage_core::settings::Measure;

    use super::*;

    #[test]
    fn any_single_condition_turns_glass_off() {
        let good = Conditions {
            accent: None,
            build: GLASS_MIN_BUILD,
            transparency: true,
            high_contrast: false,
            battery_saver: false,
            animations: true,
        };
        assert!(good.allow_glass());
        assert!(good.allow_motion());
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
            assert!(!bad.allow_glass(), "{bad:?}");
        }
    }

    #[test]
    fn nothing_moves_without_animation_effects_or_with_the_battery_saver() {
        let good = Conditions {
            accent: None,
            build: GLASS_MIN_BUILD,
            transparency: false,
            high_contrast: false,
            battery_saver: false,
            animations: true,
        };
        assert!(good.allow_motion(), "glass and motion are two things");
        let off = Conditions {
            animations: false,
            ..good
        };
        let saving = Conditions {
            battery_saver: true,
            ..good
        };
        assert!(!off.allow_motion() && !saving.allow_motion());
    }

    type Rgb = [f64; 3];

    fn over(rgba: u32, below: Rgb) -> Rgb {
        let [r, g, b, a] = rgba.to_be_bytes().map(|byte| f64::from(byte) / 255.);
        [r, g, b]
            .into_iter()
            .zip(below)
            .map(|(c, below)| c * a + below * (1. - a))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    /// The contrast ratio of WCAG.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let light = |color: Rgb| {
            let [r, g, b] = color.map(|c| match c <= 0.040_45 {
                true => c / 12.92,
                false => ((c + 0.055) / 1.055).powf(2.4),
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable_on_a_solid_window() {
        let (least, most, _) = Measure::Shade.range();
        let shades = (least..=most).map(|shade| (true, shade));
        for (dark, shade) in shades.chain([(false, 0)]) {
            let palette = Palette::new(dark, shade, None, true);
            let window = over(palette.window, [0.; 3]);
            let sheet = over(palette.sheet, window);
            let card = over(palette.card, sheet);
            let hover = over(palette.hover, sheet);
            for below in [window, sheet, card, hover] {
                for text in [palette.text, palette.quiet] {
                    let ratio = contrast(over(text, below), below);
                    assert!(ratio >= 4.5, "{dark} {text:x} {ratio}");
                }
            }
            assert!(contrast(over(palette.field, window), window) >= 3.);
        }
    }

    #[test]
    fn names_stay_readable_over_anything_at_the_usual_strength() {
        let settings = apilage_core::settings::Settings::default();
        let (usual, shade) = (settings.translucency, settings.dark_shade);
        for (dark, worst) in [(true, [1.; 3]), (false, [0.; 3])] {
            let palette = Palette::new(dark, shade, Some(usual), true);
            let window = over(palette.window, worst);
            for below in [window, over(palette.sheet, window)] {
                assert!(contrast(over(palette.text, below), below) >= 4.5, "{dark}");
                assert!(contrast(over(palette.quiet, below), below) >= 3., "{dark}");
            }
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
