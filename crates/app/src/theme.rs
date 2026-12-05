//! Design tokens for the desktop's chrome: two default
//! skins designed together, a dark and a light one, neither an inversion of
//! the other. Terminal text is the brightest, sharpest thing on screen;
//! chrome stays lower in contrast with one accent color.
//!
//! The chrome is drawn from the same color scheme the daemon gives the
//! terminals (`Settings::scheme`), so the window is one theme: Dreamer's
//! two schemes come with these hand-tuned skins, and any other scheme gets
//! chrome derived from its own background, foreground, and ANSI colors.
//! The terminal's colors themselves stay canonical state, set
//! by the daemon; the chrome only follows them.

use gpui::{Rgba, Window, rgb, rgba};
use terminal_core::schemes::Scheme;
use terminal_ghostty::core as terminal_core;

/// Semantic chrome colors.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Theme {
    pub name: &'static str,
    /// The window behind everything.
    pub background: u32,
    /// Tab strip and sidebar.
    pub surface: u32,
    /// Floating layers: the command palette.
    pub raised: u32,
    /// The gaps between panes.
    pub divider: u32,
    /// The selected tab, session, or palette row.
    pub selected: u32,
    pub text: u32,
    /// Secondary text: inactive tabs, labels.
    pub muted: u32,
    /// The quietest readable text: hints, the zoom control.
    pub faint: u32,
    /// The one accent: drag preview, links.
    pub accent: u32,
    /// The focused pane's hairline and the palette border.
    pub focus: u32,
    pub danger: u32,
    pub danger_surface: u32,
    pub danger_text: u32,
    pub warning: u32,
    pub warning_surface: u32,
    pub warning_text: u32,
    /// The visual bell's wash: RGBA.
    pub flash: u32,
    /// A highlighted line's wash (a filter's decoration): RGBA.
    pub mark: u32,
    /// Success: a passing badge, a diff's added lines.
    pub success: u32,
    /// Highlighted code: keywords, strings, numbers, and types (comments
    /// are `faint`). From the scheme's ANSI colours.
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub kind: u32,
}

pub(crate) const DARK: Theme = Theme {
    name: "default-dark",
    background: 0x14161a,
    surface: 0x101216,
    raised: 0x1f232a,
    divider: 0x1f232a,
    selected: 0x2a2f38,
    text: 0xe6e6e6,
    muted: 0xb8bec8,
    faint: 0x9aa0aa,
    accent: 0x8ab4f8,
    focus: 0x3d4a5c,
    danger: 0xf28b82,
    danger_surface: 0x5a2a2a,
    danger_text: 0xf0d0d0,
    warning: 0xd7b46a,
    warning_surface: 0x3a2f1c,
    warning_text: 0xf0dcb0,
    flash: 0xffffff22,
    mark: 0x8ab4f833,
    // dreamer-dark's green, magenta, yellow, and cyan.
    success: 0x81c995,
    keyword: 0xd7aefb,
    string: 0x81c995,
    number: 0xfdd663,
    kind: 0x78d9ec,
};

/// Warm neutrals rather than an inverted dark: paper-like background,
/// slightly darker chrome, a deeper accent so it reads on light ground.
pub(crate) const LIGHT: Theme = Theme {
    name: "default-light",
    background: 0xf6f6f4,
    surface: 0xecebe7,
    raised: 0xffffff,
    divider: 0xd9d7d1,
    selected: 0xdedcd5,
    text: 0x1f2328,
    muted: 0x454b56,
    faint: 0x585f6b,
    accent: 0x2f6fde,
    focus: 0x9db4dc,
    danger: 0xb3261e,
    danger_surface: 0xfbe3e0,
    danger_text: 0x6e1a14,
    warning: 0x7d5600,
    warning_surface: 0xfbefd2,
    warning_text: 0x4d3600,
    flash: 0x0000001a,
    mark: 0x2f6fde2e,
    // dreamer-light's green, magenta, yellow, and cyan.
    success: 0x1e7a3c,
    keyword: 0x8a3ab9,
    string: 0x1e7a3c,
    number: 0x7d5600,
    kind: 0x0b7285,
};

/// The window's skin: the one for the scheme in force (see `live`).
pub(crate) fn for_window(_window: &Window) -> Theme {
    crate::live::with(|l| l.preview.unwrap_or(l.theme))
        .unwrap_or_else(|| for_scheme(terminal_core::schemes::default()))
}

impl Theme {
    /// The colours that say where a window is: the line under its place
    /// tab and its active window tab, and the focused pane's hairline.
    /// This machine has the accent; a host has one of the scheme's four
    /// other hues, picked by its name, so the same host is the same
    /// colour every time and a host's window is told from a local one.
    pub(crate) fn place(&self, host: Option<&str>) -> (u32, u32) {
        let Some(host) = host else {
            return (self.accent, self.focus);
        };
        let hues = [self.kind, self.keyword, self.string, self.number];
        // FNV-1a: stable across runs and machines, unlike the std hasher.
        let hash = host.bytes().fold(0x811c_9dc5_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        let line = hues[(hash >> 16) as usize % hues.len()];
        (line, mix(self.background, line, 0.5))
    }
}

fn hex(c: terminal_core::Rgb) -> u32 {
    (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)
}

/// `a` moved toward `b` by `t` (0 to 1), per channel.
fn mix(a: u32, b: u32, t: f64) -> u32 {
    let ch = |c: u32, s: u32| f64::from((c >> s) & 0xff);
    let m = |s: u32| ((ch(a, s) * (1.0 - t) + ch(b, s) * t).round() as u32).min(255) << s;
    m(16) | m(8) | m(0)
}

/// WCAG 2 contrast ratio between two sRGB colors.
pub(crate) fn contrast(a: u32, b: u32) -> f64 {
    fn lum(c: u32) -> f64 {
        let ch = |shift: u32| {
            let v = f64::from((c >> shift) & 0xff) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fg` softened toward `bg` by up to `t`, but never below 4.5:1 against
/// any of `grounds` (or the scheme's own contrast, if that is lower).
fn readable(fg: u32, bg: u32, t: f64, grounds: &[u32]) -> u32 {
    let floor = grounds
        .iter()
        .map(|g| contrast(fg, *g))
        .fold(f64::MAX, f64::min)
        .min(4.5);
    let mut k = t;
    loop {
        let c = mix(fg, bg, k);
        if k <= 0.0 || grounds.iter().all(|g| contrast(c, *g) >= floor) {
            return c;
        }
        k = (k - 0.02).max(0.0);
    }
}

/// The skin for `scheme`: Dreamer's own pair as designed, any other scheme
/// derived from its colors.
pub(crate) fn for_scheme(scheme: &Scheme) -> Theme {
    let mut t = derived(scheme);
    // What the scheme's file sets itself wins over what is derived.
    for &(token, c) in scheme.chrome {
        let c = hex(c);
        match token {
            "background" => t.background = c,
            "surface" => t.surface = c,
            "raised" => t.raised = c,
            "divider" => t.divider = c,
            "selected" => t.selected = c,
            "text" => t.text = c,
            "muted" => t.muted = c,
            "faint" => t.faint = c,
            "accent" => {
                t.accent = c;
                t.mark = (c << 8) | (t.mark & 0xff);
            }
            "focus" => t.focus = c,
            "danger" => t.danger = c,
            "danger_surface" => t.danger_surface = c,
            "danger_text" => t.danger_text = c,
            "warning" => t.warning = c,
            "warning_surface" => t.warning_surface = c,
            "warning_text" => t.warning_text = c,
            _ => {}
        }
    }
    t
}

/// The chrome drawn from a scheme's own colors (Dreamer's two schemes come
/// with theirs).
fn derived(scheme: &Scheme) -> Theme {
    match scheme.name {
        "dreamer-dark" => return DARK,
        "dreamer-light" => return LIGHT,
        _ => {}
    }
    let light = scheme.appearance == terminal_core::schemes::Appearance::Light;
    let bg = hex(scheme.background);
    let fg = hex(scheme.foreground);
    let ansi = |i: usize| hex(scheme.ansi[i]);
    // A surface `t` of the way toward the text, but never so far that the
    // text on it drops below what the scheme itself gives (at most 4.5:1).
    let floor = contrast(fg, bg).min(4.5);
    let step = |t: f64| {
        let mut k = t;
        while k > 0.0 && contrast(fg, mix(bg, fg, k)) < floor {
            k = (k - 0.01).max(0.0);
        }
        mix(bg, fg, k)
    };
    let (surface, raised, divider, selected) = if light {
        (step(0.04), mix(bg, 0xffffff, 0.6), step(0.12), step(0.10))
    } else {
        (step(0.03), step(0.07), step(0.08), step(0.13))
    };
    let grounds = [bg, surface, raised, selected];
    // The scheme's blue: a cursor color is often pale or close to the
    // background, which reads poorly as an accent line.
    let accent = if light { ansi(4) } else { ansi(12) };
    let danger = ansi(1);
    let warning = ansi(3);
    Theme {
        name: scheme.name,
        background: bg,
        surface,
        raised,
        divider,
        selected,
        text: fg,
        muted: readable(fg, bg, 0.25, &grounds),
        faint: readable(fg, bg, 0.4, &grounds),
        accent,
        focus: mix(bg, accent, 0.5),
        danger: readable(danger, bg, 0.0, &[raised]),
        danger_surface: mix(bg, danger, 0.18),
        danger_text: readable(fg, danger, 0.0, &[mix(bg, danger, 0.18)]),
        warning: readable(warning, bg, 0.0, &[surface]),
        warning_surface: mix(bg, warning, 0.16),
        warning_text: readable(fg, warning, 0.0, &[mix(bg, warning, 0.16)]),
        flash: (if light { 0x0000_0000 } else { 0xffff_ff00 }) | 0x22,
        mark: (accent << 8) | 0x33,
        success: readable(ansi(2), bg, 0.0, &[surface]),
        keyword: ansi(5),
        string: ansi(2),
        number: ansi(3),
        kind: ansi(6),
    }
}

pub(crate) fn c(hex: u32) -> Rgba {
    rgb(hex)
}

pub(crate) fn ca(hex: u32) -> Rgba {
    rgba(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_skins_keep_readable_text_on_every_surface() {
        for t in [DARK, LIGHT] {
            for (fg, name) in [(t.text, "text"), (t.muted, "muted"), (t.faint, "faint")] {
                for (bg, where_) in [
                    (t.background, "background"),
                    (t.surface, "surface"),
                    (t.raised, "raised"),
                    (t.selected, "selected"),
                ] {
                    let r = contrast(fg, bg);
                    assert!(r >= 4.5, "{}: {name} on {where_} is {r:.2}:1", t.name);
                }
            }
            for (fg, bg, name) in [
                (t.danger_text, t.danger_surface, "danger text"),
                (t.warning_text, t.warning_surface, "warning text"),
                (t.danger, t.raised, "kill label in the palette"),
                (t.warning, t.surface, "status in the tab strip"),
            ] {
                let r = contrast(fg, bg);
                assert!(r >= 4.5, "{}: {name} is {r:.2}:1", t.name);
            }
        }
    }

    #[test]
    fn dreamers_skins_take_component_colours_from_their_schemes() {
        for (t, s) in [
            (DARK, terminal_core::schemes::dreamer_dark()),
            (LIGHT, terminal_core::schemes::dreamer_light()),
        ] {
            assert_eq!(for_scheme(s).success, t.success);
            assert_eq!(t.success, hex(s.ansi[2]), "{}", t.name);
            assert_eq!(t.keyword, hex(s.ansi[5]), "{}", t.name);
            assert_eq!(t.number, hex(s.ansi[3]), "{}", t.name);
            assert_eq!(t.kind, hex(s.ansi[6]), "{}", t.name);
        }
    }

    #[test]
    fn a_host_has_its_own_colour_and_this_machine_the_accent() {
        for t in [DARK, LIGHT] {
            assert_eq!(t.place(None), (t.accent, t.focus));
            let (line, frame) = t.place(Some("devbox"));
            assert_eq!(
                t.place(Some("devbox")),
                (line, frame),
                "the same every time"
            );
            assert_ne!(line, t.accent, "{}", t.name);
            assert_ne!(frame, t.focus, "{}", t.name);
            // Hosts are spread over more than one colour.
            let seen: std::collections::BTreeSet<u32> =
                ["devbox", "quark", "build", "db", "edge", "lab"]
                    .iter()
                    .map(|h| t.place(Some(h)).0)
                    .collect();
            assert!(seen.len() >= 3, "{}: {seen:x?}", t.name);
        }
    }

    #[test]
    fn the_light_skin_is_designed_not_inverted() {
        let invert = |c: u32| 0xffffff - c;
        let pairs = [
            (DARK.background, LIGHT.background),
            (DARK.surface, LIGHT.surface),
            (DARK.accent, LIGHT.accent),
            (DARK.text, LIGHT.text),
        ];
        assert!(pairs.iter().all(|(d, l)| invert(*d) != *l));
    }

    #[test]
    fn every_scheme_gets_chrome_drawn_from_its_own_colors() {
        for scheme in terminal_core::schemes::all() {
            let t = for_scheme(scheme);
            assert_eq!(t.background, hex(scheme.background), "{}", scheme.name);
            // Chrome text is as readable as the scheme's own text allows.
            let own = contrast(hex(scheme.foreground), hex(scheme.background)).min(4.5);
            for (fg, name) in [(t.text, "text"), (t.muted, "muted"), (t.faint, "faint")] {
                for bg in [t.background, t.surface, t.raised, t.selected] {
                    let r = contrast(fg, bg);
                    assert!(
                        r + 0.5 >= own,
                        "{}: {name} is {r:.2}:1 (scheme text {own:.2}:1)",
                        scheme.name
                    );
                }
            }
        }
    }

    #[test]
    fn a_schemes_own_chrome_colors_win_over_derived_ones() {
        let mut s = *terminal_core::schemes::find("nord").expect("nord");
        let derived = for_scheme(&s);
        const ORANGE: [(&str, terminal_core::Rgb); 1] =
            [("accent", terminal_core::schemes::rgb(0xff8800))];
        s.chrome = &ORANGE;
        let t = for_scheme(&s);
        assert_eq!(t.accent, 0xff8800);
        assert_eq!(
            t.mark >> 8,
            0xff8800,
            "the decoration wash follows the accent"
        );
        assert_eq!(t.surface, derived.surface, "the rest stays derived");
    }
}
