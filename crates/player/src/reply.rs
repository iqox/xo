use xo_command::CommandError;
use xo_protocol::CommandMessage;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Phrase {
    pub key: Option<&'static str>,
    pub english: &'static str,
}

impl Phrase {
    pub(crate) const PLAIN: Self = Self {
        key: None,
        english: "{}",
    };
    pub(crate) const TOO_FAST: Self = Self {
        key: None,
        english: "You are sending messages too fast.",
    };
    pub(crate) const UNKNOWN: Self = Self::new("%commands.generic.unknown", "Unknown command: {}");
    pub(crate) const SYNTAX: Self =
        Self::new("%commands.generic.syntax", "Syntax error: \"{}>>{}<<{}\"");
    pub(crate) const TOO_BIG: Self = Self::new(
        "%commands.generic.num.tooBig",
        "The number you have entered ({}) is too big, it must be at most {}",
    );
    pub(crate) const TOO_SMALL: Self = Self::new(
        "%commands.generic.num.tooSmall",
        "The number you have entered ({}) is too small, it must be at least {}",
    );

    pub(crate) const fn new(key: &'static str, english: &'static str) -> Self {
        Self {
            key: Some(key),
            english,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    pub is_success: bool,
    pub phrase: Phrase,
    pub parameters: Vec<String>,
}

impl Reply {
    pub fn done(text: impl Into<String>) -> Self {
        Self::success(Phrase::PLAIN, [text.into()])
    }

    pub fn failed(text: impl Into<String>) -> Self {
        Self::failure(Phrase::PLAIN, [text.into()])
    }

    pub(crate) fn success<const N: usize>(phrase: Phrase, parameters: [String; N]) -> Self {
        Self {
            is_success: true,
            phrase,
            parameters: parameters.into(),
        }
    }

    pub(crate) fn failure<const N: usize>(phrase: Phrase, parameters: [String; N]) -> Self {
        Self {
            is_success: false,
            phrase,
            parameters: parameters.into(),
        }
    }

    #[must_use]
    pub fn in_english(&self) -> String {
        let mut text = String::new();
        let mut parameters = self.parameters.iter();
        for (index, part) in self.phrase.english.split("{}").enumerate() {
            if index > 0 {
                text.extend(parameters.next().map(String::as_str));
            }
            text.push_str(part);
        }
        text
    }

    pub(crate) fn into_message(self) -> CommandMessage {
        match self.phrase.key {
            Some(key) => CommandMessage {
                is_success: self.is_success,
                text: key.to_owned(),
                parameters: self.parameters,
            },
            None => CommandMessage {
                is_success: self.is_success,
                text: self.in_english(),
                parameters: Vec::new(),
            },
        }
    }
}

impl From<CommandError> for Reply {
    fn from(error: CommandError) -> Self {
        match error {
            CommandError::Unknown(name) => Self::failure(Phrase::UNKNOWN, [name]),
            CommandError::Unexpected {
                before,
                found,
                after,
            } => Self::failure(Phrase::SYNTAX, [before, found, after]),
            CommandError::TooSmall { value, min } => {
                Self::failure(Phrase::TOO_SMALL, [value.to_string(), min.to_string()])
            }
            CommandError::TooBig { value, max } => {
                Self::failure(Phrase::TOO_BIG, [value.to_string(), max.to_string()])
            }
        }
    }
}
