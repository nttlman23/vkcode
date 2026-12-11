//! Смысловое оформление текста и цвета темы.

use ratatui::style::{Color, Modifier, Style};

/// Роль фрагмента текста. Цвет роли задаёт тема.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Text,
    /// Служебное: рамки, адреса, подписи.
    Dim,
    Heading,
    Marker,
    Quote,
    Link,
    Html,
    Code,
    Keyword,
    String,
    Comment,
    Number,
    Function,
    Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mark {
    pub tone: Tone,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
}

impl Mark {
    pub const TEXT: Mark = Mark::tone(Tone::Text);

    pub const fn tone(tone: Tone) -> Self {
        Self {
            tone,
            bold: false,
            italic: false,
            strike: false,
            underline: false,
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub const fn strike(mut self) -> Self {
        self.strike = true;
        self
    }

    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Накладывает вложенное оформление на внешнее.
    pub fn with(self, inner: Mark) -> Self {
        Self {
            tone: if inner.tone == Tone::Text {
                self.tone
            } else {
                inner.tone
            },
            bold: self.bold || inner.bold,
            italic: self.italic || inner.italic,
            strike: self.strike || inner.strike,
            underline: self.underline || inner.underline,
        }
    }
}

/// Роли, цвет которых задаётся в `[themes.*]`, под именами из конфига.
const TONES: [(&str, Tone); 14] = [
    ("text", Tone::Text),
    ("dim", Tone::Dim),
    ("heading", Tone::Heading),
    ("marker", Tone::Marker),
    ("quote", Tone::Quote),
    ("link", Tone::Link),
    ("html", Tone::Html),
    ("code", Tone::Code),
    ("keyword", Tone::Keyword),
    ("string", Tone::String),
    ("comment", Tone::Comment),
    ("number", Tone::Number),
    ("function", Tone::Function),
    ("type", Tone::Type),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    tones: [Color; TONES.len()],
    background: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Theme {
    /// Для тёмного фона. Фон и текст берутся у терминала.
    pub const DARK: Theme = Theme {
        tones: [
            Color::Reset,
            Color::DarkGray,
            Color::Cyan,
            Color::Magenta,
            Color::Yellow,
            Color::LightBlue,
            Color::DarkGray,
            Color::Green,
            Color::Magenta,
            Color::Green,
            Color::DarkGray,
            Color::Yellow,
            Color::LightBlue,
            Color::Cyan,
        ],
        background: Color::Reset,
    };

    /// Со своим светлым фоном, поэтому читается в любом терминале.
    pub const LIGHT: Theme = Theme {
        tones: [
            rgb(0x1a1a1a),
            rgb(0x6b7280),
            rgb(0x005f87),
            rgb(0x8700af),
            rgb(0x875f00),
            rgb(0x0055cc),
            rgb(0x6b7280),
            rgb(0x00661a),
            rgb(0x8700af),
            rgb(0x00661a),
            rgb(0x6b7280),
            rgb(0xa04000),
            rgb(0x0055cc),
            rgb(0x005f87),
        ],
        background: rgb(0xffffff),
    };

    /// Встроенные темы: имя в конфиге и цвета. Первые две были с самого начала,
    /// остальные повторяют известные схемы редакторов, каждая со своим фоном.
    pub const BUILT_IN: &[(&str, Theme)] = &[
        ("dark", Theme::DARK),
        ("light", Theme::LIGHT),
        (
            "vscode-dark",
            Theme {
                tones: [
                    rgb(0xd4d4d4),
                    rgb(0x8b8b8b),
                    rgb(0x569cd6),
                    rgb(0x6796e6),
                    rgb(0x6a9955),
                    rgb(0x3794ff),
                    rgb(0x808080),
                    rgb(0xce9178),
                    rgb(0x569cd6),
                    rgb(0xce9178),
                    rgb(0x6a9955),
                    rgb(0xb5cea8),
                    rgb(0xdcdcaa),
                    rgb(0x4ec9b0),
                ],
                background: rgb(0x1f1f1f),
            },
        ),
        (
            "one-dark",
            Theme {
                tones: [
                    rgb(0xabb2bf),
                    rgb(0x7f848e),
                    rgb(0xe06c75),
                    rgb(0xc678dd),
                    rgb(0x98c379),
                    rgb(0x61afef),
                    rgb(0xe06c75),
                    rgb(0x98c379),
                    rgb(0xc678dd),
                    rgb(0x98c379),
                    rgb(0x7f848e),
                    rgb(0xd19a66),
                    rgb(0x61afef),
                    rgb(0xe5c07b),
                ],
                background: rgb(0x282c34),
            },
        ),
        (
            "dracula",
            Theme {
                tones: [
                    rgb(0xf8f8f2),
                    rgb(0x7b88c2),
                    rgb(0xbd93f9),
                    rgb(0xff79c6),
                    rgb(0xf1fa8c),
                    rgb(0x8be9fd),
                    rgb(0xff79c6),
                    rgb(0x50fa7b),
                    rgb(0xff79c6),
                    rgb(0xf1fa8c),
                    rgb(0x7b88c2),
                    rgb(0xbd93f9),
                    rgb(0x50fa7b),
                    rgb(0x8be9fd),
                ],
                background: rgb(0x282a36),
            },
        ),
        (
            "monokai",
            Theme {
                tones: [
                    rgb(0xf8f8f2),
                    rgb(0x908b73),
                    rgb(0xa6e22e),
                    rgb(0xf92672),
                    rgb(0xe6db74),
                    rgb(0x66d9ef),
                    rgb(0xf92672),
                    rgb(0xe6db74),
                    rgb(0xf92672),
                    rgb(0xe6db74),
                    rgb(0x908b73),
                    rgb(0xae81ff),
                    rgb(0xa6e22e),
                    rgb(0x66d9ef),
                ],
                background: rgb(0x272822),
            },
        ),
        (
            "solarized-dark",
            Theme {
                tones: [
                    rgb(0x93a1a1),
                    rgb(0x6c8a94),
                    rgb(0x268bd2),
                    rgb(0xd33682),
                    rgb(0x2aa198),
                    rgb(0x268bd2),
                    rgb(0xcb4b16),
                    rgb(0x2aa198),
                    rgb(0x859900),
                    rgb(0x2aa198),
                    rgb(0x6c8a94),
                    rgb(0xd33682),
                    rgb(0x268bd2),
                    rgb(0xb58900),
                ],
                background: rgb(0x002b36),
            },
        ),
        (
            "gruvbox-dark",
            Theme {
                tones: [
                    rgb(0xebdbb2),
                    rgb(0xa89984),
                    rgb(0xfabd2f),
                    rgb(0xfe8019),
                    rgb(0x8ec07c),
                    rgb(0x83a598),
                    rgb(0xfe8019),
                    rgb(0xb8bb26),
                    rgb(0xfb4934),
                    rgb(0xb8bb26),
                    rgb(0xa89984),
                    rgb(0xd3869b),
                    rgb(0x8ec07c),
                    rgb(0xfabd2f),
                ],
                background: rgb(0x282828),
            },
        ),
        (
            "nord",
            Theme {
                tones: [
                    rgb(0xd8dee9),
                    rgb(0x7b88a1),
                    rgb(0x88c0d0),
                    rgb(0x81a1c1),
                    rgb(0xa3be8c),
                    rgb(0x88c0d0),
                    rgb(0x81a1c1),
                    rgb(0xa3be8c),
                    rgb(0x81a1c1),
                    rgb(0xa3be8c),
                    rgb(0x7b88a1),
                    rgb(0xb48ead),
                    rgb(0x88c0d0),
                    rgb(0x8fbcbb),
                ],
                background: rgb(0x2e3440),
            },
        ),
        (
            "github-dark",
            Theme {
                tones: [
                    rgb(0xc9d1d9),
                    rgb(0x8b949e),
                    rgb(0x58a6ff),
                    rgb(0xff7b72),
                    rgb(0x8b949e),
                    rgb(0x58a6ff),
                    rgb(0x7ee787),
                    rgb(0xa5d6ff),
                    rgb(0xff7b72),
                    rgb(0xa5d6ff),
                    rgb(0x8b949e),
                    rgb(0x79c0ff),
                    rgb(0xd2a8ff),
                    rgb(0xffa657),
                ],
                background: rgb(0x0d1117),
            },
        ),
        (
            "catppuccin-mocha",
            Theme {
                tones: [
                    rgb(0xcdd6f4),
                    rgb(0x7f849c),
                    rgb(0x89b4fa),
                    rgb(0xf38ba8),
                    rgb(0xa6adc8),
                    rgb(0x89dceb),
                    rgb(0xfab387),
                    rgb(0xa6e3a1),
                    rgb(0xcba6f7),
                    rgb(0xa6e3a1),
                    rgb(0x7f849c),
                    rgb(0xfab387),
                    rgb(0x89b4fa),
                    rgb(0xf9e2af),
                ],
                background: rgb(0x1e1e2e),
            },
        ),
        (
            "tokyo-night",
            Theme {
                tones: [
                    rgb(0xc0caf5),
                    rgb(0x737aa2),
                    rgb(0x7aa2f7),
                    rgb(0xbb9af7),
                    rgb(0x9ece6a),
                    rgb(0x7dcfff),
                    rgb(0xf7768e),
                    rgb(0x9ece6a),
                    rgb(0xbb9af7),
                    rgb(0x9ece6a),
                    rgb(0x737aa2),
                    rgb(0xff9e64),
                    rgb(0x7aa2f7),
                    rgb(0x2ac3de),
                ],
                background: rgb(0x1a1b26),
            },
        ),
        (
            "vscode-light",
            Theme {
                tones: [
                    rgb(0x1f1f1f),
                    rgb(0x6e7681),
                    rgb(0x800000),
                    rgb(0x0451a5),
                    rgb(0x0451a5),
                    rgb(0x005fb8),
                    rgb(0x800000),
                    rgb(0xa31515),
                    rgb(0x0000ff),
                    rgb(0xa31515),
                    rgb(0x008000),
                    rgb(0x098658),
                    rgb(0x795e26),
                    rgb(0x267f99),
                ],
                background: rgb(0xffffff),
            },
        ),
        (
            "one-light",
            Theme {
                tones: [
                    rgb(0x383a42),
                    rgb(0x696c77),
                    rgb(0xe45649),
                    rgb(0xa626a4),
                    rgb(0x696c77),
                    rgb(0x4078f2),
                    rgb(0xe45649),
                    rgb(0x50a14f),
                    rgb(0xa626a4),
                    rgb(0x50a14f),
                    rgb(0x696c77),
                    rgb(0x986801),
                    rgb(0x4078f2),
                    rgb(0xc18401),
                ],
                background: rgb(0xfafafa),
            },
        ),
        (
            "solarized-light",
            Theme {
                tones: [
                    rgb(0x4f646b),
                    rgb(0x6f8489),
                    rgb(0x2075b8),
                    rgb(0xc02a73),
                    rgb(0x1d8279),
                    rgb(0x2075b8),
                    rgb(0xb8420f),
                    rgb(0x1d8279),
                    rgb(0x6c7c00),
                    rgb(0x1d8279),
                    rgb(0x6f8489),
                    rgb(0xc02a73),
                    rgb(0x2075b8),
                    rgb(0x946f00),
                ],
                background: rgb(0xfdf6e3),
            },
        ),
        (
            "gruvbox-light",
            Theme {
                tones: [
                    rgb(0x3c3836),
                    rgb(0x7c6f64),
                    rgb(0xb57614),
                    rgb(0xaf3a03),
                    rgb(0x427b58),
                    rgb(0x076678),
                    rgb(0xaf3a03),
                    rgb(0x79740e),
                    rgb(0x9d0006),
                    rgb(0x79740e),
                    rgb(0x7c6f64),
                    rgb(0x8f3f71),
                    rgb(0x427b58),
                    rgb(0xb57614),
                ],
                background: rgb(0xfbf1c7),
            },
        ),
        (
            "github-light",
            Theme {
                tones: [
                    rgb(0x24292f),
                    rgb(0x6e7781),
                    rgb(0x0550ae),
                    rgb(0xcf222e),
                    rgb(0x57606a),
                    rgb(0x0969da),
                    rgb(0x116329),
                    rgb(0x0a3069),
                    rgb(0xcf222e),
                    rgb(0x0a3069),
                    rgb(0x6e7781),
                    rgb(0x0550ae),
                    rgb(0x8250df),
                    rgb(0x953800),
                ],
                background: rgb(0xffffff),
            },
        ),
        (
            "catppuccin-latte",
            Theme {
                tones: [
                    rgb(0x4c4f69),
                    rgb(0x6c6f85),
                    rgb(0x1e66f5),
                    rgb(0xd20f39),
                    rgb(0x6c6f85),
                    rgb(0x0378b5),
                    rgb(0xc4520a),
                    rgb(0x2f7d1f),
                    rgb(0x8839ef),
                    rgb(0x2f7d1f),
                    rgb(0x6c6f85),
                    rgb(0xc4520a),
                    rgb(0x1e66f5),
                    rgb(0xa76a0f),
                ],
                background: rgb(0xeff1f5),
            },
        ),
    ];

    /// Встроенная тема по имени.
    pub fn named(name: &str) -> Option<Theme> {
        let found = Self::BUILT_IN.iter().find(|(n, _)| *n == name);
        found.map(|(_, theme)| theme.clone())
    }

    /// Задаёт цвет роли. `false`: такой роли нет.
    pub fn set(&mut self, role: &str, color: Color) -> bool {
        if role == "background" {
            self.background = color;
            return true;
        }
        let Some(index) = TONES.iter().position(|(name, _)| *name == role) else {
            return false;
        };
        self.tones[index] = color;
        true
    }

    fn color(&self, tone: Tone) -> Color {
        let index = TONES.iter().position(|(_, t)| *t == tone);
        index.map_or(Color::Reset, |i| self.tones[i])
    }

    /// Приводит цвета к тому, что умеет терминал.
    pub fn fitted(mut self, depth: Depth) -> Self {
        for color in self.tones.iter_mut().chain([&mut self.background]) {
            *color = depth.fit(*color);
        }
        self
    }

    /// Стиль всего экрана.
    pub fn base(&self) -> Style {
        Style::new().fg(self.color(Tone::Text)).bg(self.background)
    }

    pub fn style(&self, mark: Mark) -> Style {
        let mut style = Style::new().fg(self.color(mark.tone));
        for (on, modifier) in [
            (mark.bold, Modifier::BOLD),
            (mark.italic, Modifier::ITALIC),
            (mark.strike, Modifier::CROSSED_OUT),
            (mark.underline, Modifier::UNDERLINED),
        ] {
            if on {
                style = style.add_modifier(modifier);
            }
        }
        style
    }
}

/// Цвет из конфига: `#rrggbb`, имя, номер 0–255 или `default`.
pub fn parse_color(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("default") {
        return Some(Color::Reset);
    }
    if let Some(hex) = text.strip_prefix('#') {
        let valid = hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit());
        return valid
            .then(|| u32::from_str_radix(hex, 16).ok().map(rgb))
            .flatten();
    }
    text.parse().ok()
}

/// Сколько цветов показывает терминал.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    True,
    Indexed,
    Ansi,
}

impl Depth {
    pub fn from_system() -> Self {
        if cfg!(windows) {
            return Self::True;
        }
        let var = |name| std::env::var(name).unwrap_or_default();
        Self::from_env(&var("COLORTERM"), &var("TERM"))
    }

    fn from_env(colorterm: &str, term: &str) -> Self {
        if matches!(colorterm, "truecolor" | "24bit") || term.ends_with("-direct") {
            Self::True
        } else if term.contains("256color") {
            Self::Indexed
        } else {
            Self::Ansi
        }
    }

    fn fit(self, color: Color) -> Color {
        match (self, color) {
            (Self::Indexed, Color::Rgb(r, g, b)) => Color::Indexed(to_indexed(r, g, b)),
            (Self::Ansi, Color::Rgb(r, g, b)) => to_ansi(r, g, b),
            (Self::Ansi, Color::Indexed(i)) if i >= 16 => {
                let (r, g, b) = from_indexed(i);
                to_ansi(r, g, b)
            }
            _ => color,
        }
    }
}

const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn from_indexed(index: u8) -> (u8, u8, u8) {
    if index >= 232 {
        let gray = 8 + (index - 232) * 10;
        return (gray, gray, gray);
    }
    let i = index.saturating_sub(16) as usize;
    (CUBE[i / 36], CUBE[i / 6 % 6], CUBE[i % 6])
}

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let d = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

fn to_indexed(r: u8, g: u8, b: u8) -> u8 {
    let nearest = (16..=255).min_by_key(|i| distance(from_indexed(*i), (r, g, b)));
    nearest.unwrap_or(15)
}

fn to_ansi(r: u8, g: u8, b: u8) -> Color {
    const ANSI: [(Color, (u8, u8, u8)); 16] = [
        (Color::Black, (0, 0, 0)),
        (Color::Red, (170, 0, 0)),
        (Color::Green, (0, 170, 0)),
        (Color::Yellow, (170, 85, 0)),
        (Color::Blue, (0, 0, 170)),
        (Color::Magenta, (170, 0, 170)),
        (Color::Cyan, (0, 170, 170)),
        (Color::Gray, (170, 170, 170)),
        (Color::DarkGray, (85, 85, 85)),
        (Color::LightRed, (255, 85, 85)),
        (Color::LightGreen, (85, 255, 85)),
        (Color::LightYellow, (255, 255, 85)),
        (Color::LightBlue, (85, 85, 255)),
        (Color::LightMagenta, (255, 85, 255)),
        (Color::LightCyan, (85, 255, 255)),
        (Color::White, (255, 255, 255)),
    ];
    let nearest = ANSI.iter().min_by_key(|(_, c)| distance(*c, (r, g, b)));
    nearest.map_or(Color::Reset, |(color, _)| *color)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Яркость по WCAG.
    fn luminance(color: Color) -> f64 {
        let Color::Rgb(r, g, b) = color else {
            panic!("not rgb: {color:?}");
        };
        let part = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn built_in_themes_are_readable() {
        let mut names: Vec<&str> = Theme::BUILT_IN.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), 18);
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 18, "names are unique");
        // Тёмная по умолчанию берёт цвета терминала, остальные свои.
        for (name, theme) in &Theme::BUILT_IN[1..] {
            let background = theme.background;
            for ((role, _), color) in TONES.iter().zip(theme.tones) {
                let need = if *role == "text" { 4.5 } else { 3.0 };
                let got = contrast(color, background);
                assert!(got >= need, "{name}.{role}: {got:.2}");
            }
            assert!(
                (name.contains("light") || *name == "catppuccin-latte")
                    == (luminance(background) > 0.5),
                "{name}: light themes have a light background"
            );
        }
        assert_eq!(Theme::named("nord"), Some(Theme::BUILT_IN[8].1.clone()));
        assert_eq!(Theme::named("нет"), None);
    }

    #[test]
    fn every_tone_has_its_own_color_slot() {
        let mut theme = Theme::DARK;
        for (i, (name, _)) in TONES.iter().enumerate() {
            assert!(theme.set(name, Color::Indexed(i as u8)));
        }
        for (i, (_, tone)) in TONES.iter().enumerate() {
            assert_eq!(theme.color(*tone), Color::Indexed(i as u8));
        }
        assert!(!theme.set("no-such-role", Color::Red));
    }

    #[test]
    fn colors_are_parsed() {
        assert_eq!(parse_color("#7aa2f7"), Some(Color::Rgb(0x7a, 0xa2, 0xf7)));
        assert_eq!(parse_color("red"), Some(Color::Red));
        assert_eq!(parse_color("208"), Some(Color::Indexed(208)));
        assert_eq!(parse_color("default"), Some(Color::Reset));
        for bad in ["#12", "#zzzzzz", "#яяя", "", "256", "нет"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn colors_fit_the_terminal() {
        assert_eq!(Depth::from_env("truecolor", "xterm"), Depth::True);
        assert_eq!(Depth::from_env("", "xterm-256color"), Depth::Indexed);
        assert_eq!(Depth::from_env("", "linux"), Depth::Ansi);
        let white = Color::Rgb(255, 255, 255);
        assert_eq!(Depth::Indexed.fit(white), Color::Indexed(231));
        assert_eq!(Depth::Ansi.fit(white), Color::White);
        assert_eq!(Depth::Ansi.fit(Color::Indexed(196)), Color::Red);
        assert_eq!(Depth::Ansi.fit(Color::Cyan), Color::Cyan);
        let fitted = Theme::LIGHT.fitted(Depth::Ansi);
        assert_eq!(fitted.background, Color::White);
    }
}
