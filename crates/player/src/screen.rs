use xo_protocol::{
    BossChange, BossEvent, GamePacket, PlaySound, SIDEBAR_SLOT, ScoreChange, SetDisplayObjective,
    SetTitle,
};

pub const MAX_SIDEBAR_LINES: usize = 15;

const OBJECTIVE: &str = "xo";
const MAX_BOSS_TITLE: usize = 256;
const LINE_MARKS: [char; MAX_SIDEBAR_LINES] = [
    '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
];
const DEFAULT_TIMES: [u16; 3] = [10, 70, 20];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Title {
    text: String,
    subtitle: String,
    times: [u16; 3],
}

impl Title {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            subtitle: String::new(),
            times: DEFAULT_TIMES,
        }
    }

    #[must_use]
    pub fn subtitle(mut self, text: impl Into<String>) -> Self {
        self.subtitle = text.into();
        self
    }

    #[must_use]
    pub fn times(mut self, fade_in: u16, stay: u16, fade_out: u16) -> Self {
        self.times = [fade_in, stay, fade_out];
        self
    }

    pub(crate) fn push(&self, out: &mut Vec<GamePacket>) {
        let [fade_in, stay, fade_out] = self.times.map(i32::from);
        let times = SetTitle::Times {
            fade_in,
            stay,
            fade_out,
        };
        out.push(GamePacket::SetTitle(times));
        out.push(GamePacket::SetTitle(SetTitle::Title(self.text.clone())));
        if !self.subtitle.is_empty() {
            let subtitle = SetTitle::Subtitle(self.subtitle.clone());
            out.push(GamePacket::SetTitle(subtitle));
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Sidebar {
    title: String,
    lines: Vec<String>,
}

impl Sidebar {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            lines: Vec::new(),
        }
    }

    #[must_use]
    pub fn line(mut self, text: impl Into<String>) -> Self {
        if self.lines.len() < MAX_SIDEBAR_LINES {
            self.lines.push(text.into());
        }
        self
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn lines(&self) -> &[String] {
        &self.lines
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BarColour {
    Pink = 0,
    Blue = 1,
    Red = 2,
    Green = 3,
    Yellow = 4,
    #[default]
    Purple = 5,
    RebeccaPurple = 6,
    White = 7,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BarStyle {
    #[default]
    Solid = 0,
    SixParts = 1,
    TenParts = 2,
    TwelveParts = 3,
    TwentyParts = 4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BossBar {
    title: String,
    progress: f32,
    colour: BarColour,
    style: BarStyle,
}

impl BossBar {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            progress: 1.0,
            colour: BarColour::default(),
            style: BarStyle::default(),
        }
    }

    #[must_use]
    pub fn progress(mut self, progress: f32) -> Self {
        self.progress = if progress.is_nan() {
            0.0
        } else {
            progress.clamp(0.0, 1.0)
        };
        self
    }

    #[must_use]
    pub fn colour(mut self, colour: BarColour) -> Self {
        self.colour = colour;
        self
    }

    #[must_use]
    pub fn style(mut self, style: BarStyle) -> Self {
        self.style = style;
        self
    }

    fn event(&self, unique_id: i64, change: BossChange) -> GamePacket {
        GamePacket::BossEvent(BossEvent {
            unique_id,
            change,
            title: self.title.chars().take(MAX_BOSS_TITLE).collect(),
            progress: self.progress,
            colour: self.colour as u8,
            overlay: self.style as u8,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    name: String,
    volume: f32,
    pitch: f32,
}

impl Sound {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            volume: 1.0,
            pitch: 1.0,
        }
    }

    #[must_use]
    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    #[must_use]
    pub fn pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    pub(crate) fn at(&self, position: [f32; 3]) -> GamePacket {
        GamePacket::PlaySound(PlaySound {
            name: self.name.clone(),
            position,
            volume: self.volume,
            pitch: self.pitch,
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Screen {
    sidebar: Option<Sidebar>,
    boss_bar: Option<BossBar>,
}

impl Screen {
    pub(crate) fn sidebar(&self) -> Option<&Sidebar> {
        self.sidebar.as_ref()
    }

    pub(crate) fn boss_bar(&self) -> Option<&BossBar> {
        self.boss_bar.as_ref()
    }

    pub(crate) fn show_sidebar(&mut self, sidebar: &Sidebar, out: &mut Vec<GamePacket>) {
        if self
            .sidebar
            .as_ref()
            .is_some_and(|shown| shown.title != sidebar.title)
        {
            self.hide_sidebar(out);
        }
        if self.sidebar.is_none() {
            out.push(GamePacket::SetDisplayObjective(SetDisplayObjective {
                slot: SIDEBAR_SLOT,
                objective: OBJECTIVE,
                title: sidebar.title.clone(),
            }));
        }
        let shown = self.sidebar.replace(sidebar.clone()).unwrap_or_default();
        let mut removed = Vec::new();
        let mut added = Vec::new();
        for (index, (mark, id)) in LINE_MARKS.into_iter().zip(0..).enumerate() {
            let (old, new) = (shown.lines.get(index), sidebar.lines.get(index));
            if old == new {
                continue;
            }
            if old.is_some() {
                removed.push(ScoreChange::Remove {
                    id: id.into(),
                    objective: OBJECTIVE,
                });
            }
            if let Some(text) = new {
                added.push(ScoreChange::Set {
                    id: id.into(),
                    objective: OBJECTIVE,
                    score: id,
                    text: format!("{text}§{mark}"),
                });
            }
        }
        let changes = [removed, added].into_iter();
        out.extend(
            changes
                .filter(|changes| !changes.is_empty())
                .map(GamePacket::SetScore),
        );
    }

    pub(crate) fn hide_sidebar(&mut self, out: &mut Vec<GamePacket>) {
        if self.sidebar.take().is_some() {
            out.push(GamePacket::RemoveObjective(OBJECTIVE));
        }
    }

    pub(crate) fn show_boss_bar(
        &mut self,
        unique_id: i64,
        bar: &BossBar,
        out: &mut Vec<GamePacket>,
    ) {
        let Some(shown) = self.boss_bar.replace(bar.clone()) else {
            out.push(bar.event(unique_id, BossChange::Show));
            return;
        };
        let changes = [
            (shown.title != bar.title, BossChange::Title),
            (shown.progress != bar.progress, BossChange::Progress),
            (
                (shown.colour, shown.style) != (bar.colour, bar.style),
                BossChange::Style,
            ),
        ];
        let changes = changes.into_iter().filter(|(is_new, _)| *is_new);
        out.extend(changes.map(|(_, change)| bar.event(unique_id, change)));
    }

    pub(crate) fn hide_boss_bar(&mut self, unique_id: i64, out: &mut Vec<GamePacket>) {
        if let Some(bar) = self.boss_bar.take() {
            out.push(bar.event(unique_id, BossChange::Hide));
        }
    }
}
