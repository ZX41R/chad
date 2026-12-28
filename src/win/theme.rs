//! What the person has set in Windows: dark or light, a contrast theme, larger text.

use super::registry::Hive;
use crate::view::{DARK, LIGHT, Size, Theme};
use windows_sys::Win32::{Graphics::Gdi::*, UI::{Accessibility::*, WindowsAndMessaging::*}};

const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const ACCESSIBILITY: &str = "Software\\Microsoft\\Accessibility";

/// The one for apps, Windows has another one for the taskbar.
pub fn theme(hive: &Hive) -> Theme {
    if contrast() {
        return loud(|index| unsafe { GetSysColor(index) }.swap_bytes() >> 8);
    }
    let dark = hive.number(PERSONALIZE, "AppsUseLightTheme") == Some(0);
    if dark { DARK } else { LIGHT }
}

/// Whether one of the contrast themes is on.
pub fn contrast() -> bool {
    let mut info = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let known = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, info.cbSize, &raw mut info as _, 0) } != 0;
    known && info.dwFlags & HCF_HIGHCONTRASTON != 0
}

/// A contrast theme is made of a few colours people chose because they can read them.
fn loud(color: impl Fn(SYS_COLOR_INDEX) -> u32) -> Theme {
    let ink = color(COLOR_WINDOWTEXT);
    Theme { back: color(COLOR_WINDOW), line: ink, ink, dim: ink, pick: color(COLOR_HIGHLIGHT), picked: color(COLOR_HIGHLIGHTTEXT), alert: color(COLOR_HOTLIGHT) }
}

/// The panel for a screen. Larger text makes all of it larger.
pub fn size(dpi: u32) -> Size {
    Size::new(dpi * larger(&Hive::default()) / 100)
}

/// Text size from the accessibility settings, in percent.
fn larger(hive: &Hive) -> u32 {
    hive.number(ACCESSIBILITY, "TextScaleFactor").unwrap_or(100).clamp(100, 225)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A corner of the registry that goes away again.
    struct Corner(Hive);

    impl Drop for Corner {
        fn drop(&mut self) {
            Hive::default().delete_key(self.0.root.trim_end_matches('\\'));
        }
    }

    fn corner(name: &str) -> Corner {
        Corner(Hive { root: format!("Software\\chad-test-{name}-{}\\", std::process::id()) })
    }

    #[test]
    fn dark_and_light_follow_the_setting_and_light_is_the_default() {
        let c = corner("theme");
        assert_eq!(theme(&c.0), LIGHT);
        c.0.set_number(PERSONALIZE, "AppsUseLightTheme", 0);
        assert_eq!(theme(&c.0), DARK);
        c.0.set_number(PERSONALIZE, "AppsUseLightTheme", 1);
        assert_eq!(theme(&c.0), LIGHT);
    }

    #[test]
    fn a_contrast_theme_uses_the_colours_people_chose() {
        let theme = loud(|index| 0x100000 + index as u32);
        let all = [theme.back, theme.ink, theme.dim, theme.line, theme.pick, theme.picked];
        let want = [COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_WINDOWTEXT, COLOR_WINDOWTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT];
        assert_eq!(all, want.map(|index| 0x100000 + index as u32));
    }

    #[test]
    fn larger_text_stays_within_reason() {
        let c = corner("text");
        assert_eq!(larger(&c.0), 100);
        for (set, want) in [(150, 150), (225, 225), (9000, 225), (0, 100)] {
            c.0.set_number(ACCESSIBILITY, "TextScaleFactor", set);
            assert_eq!(larger(&c.0), want);
        }
    }
}
