use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Access {
    Player,
    Operator,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ParameterKind {
    Integer(RangeInclusive<i32>),
    Decimal,
    Player,
    Position,
    Item,
    Choice {
        name: &'static str,
        values: &'static [&'static str],
    },
    Word,
    Text,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    pub name: &'static str,
    pub kind: ParameterKind,
    pub is_optional: bool,
}

impl Parameter {
    #[must_use]
    pub const fn required(name: &'static str, kind: ParameterKind) -> Self {
        Self {
            name,
            kind,
            is_optional: false,
        }
    }

    #[must_use]
    pub const fn optional(name: &'static str, kind: ParameterKind) -> Self {
        Self {
            name,
            kind,
            is_optional: true,
        }
    }

    fn usage(&self) -> String {
        let kind = match &self.kind {
            ParameterKind::Integer(_) => "int".to_owned(),
            ParameterKind::Decimal => "float".to_owned(),
            ParameterKind::Player => "target".to_owned(),
            ParameterKind::Position => "x y z".to_owned(),
            ParameterKind::Item => "item".to_owned(),
            ParameterKind::Choice { values, .. } => values.join("|"),
            ParameterKind::Word | ParameterKind::Text => "text".to_owned(),
        };
        if self.is_optional {
            format!("[{}: {kind}]", self.name)
        } else {
            format!("<{}: {kind}>", self.name)
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Command {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub access: Access,
    pub overloads: Vec<Vec<Parameter>>,
}

impl Command {
    #[must_use]
    pub fn new(name: &'static str, description: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            access: Access::Player,
            overloads: Vec::new(),
        }
    }

    #[must_use]
    pub fn aliases(self, aliases: &'static [&'static str]) -> Self {
        Self { aliases, ..self }
    }

    #[must_use]
    pub fn operator(self) -> Self {
        Self {
            access: Access::Operator,
            ..self
        }
    }

    #[must_use]
    pub fn with(mut self, parameters: impl Into<Vec<Parameter>>) -> Self {
        self.overloads.push(parameters.into());
        self
    }

    #[must_use]
    pub fn is_called(&self, name: &str) -> bool {
        self.names().any(|known| known.eq_ignore_ascii_case(name))
    }

    #[must_use]
    pub fn usages(&self) -> Vec<String> {
        let usage = |overload: &Vec<Parameter>| {
            let mut usage = format!("/{}", self.name);
            for parameter in overload {
                usage.push(' ');
                usage.push_str(&parameter.usage());
            }
            usage
        };
        self.overloads.iter().map(usage).collect()
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &'static str> {
        [self.name].into_iter().chain(self.aliases.iter().copied())
    }
}
