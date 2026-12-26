use std::collections::BTreeMap;

use xo_contract::{Happening, OptionEntry, OptionValue, Question, Reply, Verdict};

use crate::saved;
use crate::timer;
use crate::wire::{ask, decide, happening};

#[diagnostic::on_unimplemented(
    message = "unsupported option kind `{Self}`: allowed kinds are bool, u8, u16, u32, i32, f32, String",
    label = "allowed kinds are bool, u8, u16, u32, i32, f32, String"
)]
pub trait OptionKind: Sized {
    fn into_value(self) -> OptionValue;
    fn from_value(value: OptionValue) -> Option<Self>;
}

#[diagnostic::on_unimplemented(
    message = "this default value does not match option kind `{T}`",
    label = "expected a default value for `{T}`"
)]
pub trait OptionDefault<T> {
    fn into_option(self) -> T;
}

impl OptionKind for bool {
    fn into_value(self) -> OptionValue {
        OptionValue::Bool(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::Bool(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for u8 {
    fn into_value(self) -> OptionValue {
        OptionValue::U8(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::U8(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for u16 {
    fn into_value(self) -> OptionValue {
        OptionValue::U16(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::U16(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for u32 {
    fn into_value(self) -> OptionValue {
        OptionValue::U32(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::U32(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for i32 {
    fn into_value(self) -> OptionValue {
        OptionValue::I32(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::I32(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for f32 {
    fn into_value(self) -> OptionValue {
        OptionValue::F32(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::F32(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionKind for String {
    fn into_value(self) -> OptionValue {
        OptionValue::Text(self)
    }

    fn from_value(value: OptionValue) -> Option<Self> {
        match value {
            OptionValue::Text(value) => Some(value),
            _ => None,
        }
    }
}

impl OptionDefault<bool> for bool {
    fn into_option(self) -> bool {
        self
    }
}

impl OptionDefault<u8> for u8 {
    fn into_option(self) -> u8 {
        self
    }
}

impl OptionDefault<u16> for u16 {
    fn into_option(self) -> u16 {
        self
    }
}

impl OptionDefault<u32> for u32 {
    fn into_option(self) -> u32 {
        self
    }
}

impl OptionDefault<i32> for i32 {
    fn into_option(self) -> i32 {
        self
    }
}

impl OptionDefault<f32> for f32 {
    fn into_option(self) -> f32 {
        self
    }
}

impl OptionDefault<String> for &str {
    fn into_option(self) -> String {
        self.to_owned()
    }
}

impl OptionDefault<String> for String {
    fn into_option(self) -> String {
        self
    }
}

#[must_use]
pub fn option_default<T: OptionKind>(value: impl OptionDefault<T>) -> T {
    value.into_option()
}

#[must_use]
pub fn option_entry<T: OptionKind>(name: &str, comment: &str, default: T) -> OptionEntry {
    OptionEntry {
        name: name.to_owned(),
        comment: comment.to_owned(),
        default: default.into_value(),
    }
}

pub fn describe_options(entries: impl FnOnce() -> Vec<OptionEntry>) {
    match happening() {
        Happening::Describe => decide(Verdict::Options(entries())),
        Happening::Due(due) => timer::run(due),
        Happening::Data { request, answer } => saved::answer(request, answer),
        Happening::Event(_) | Happening::Command { .. } | Happening::Menu { .. } => {}
    }
}

#[must_use]
pub fn read_options() -> BTreeMap<String, OptionValue> {
    match ask(Question::Options) {
        Reply::Options(values) => values.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

#[must_use]
pub fn take_option<T: OptionKind>(
    values: &mut BTreeMap<String, OptionValue>,
    name: &str,
    default: T,
) -> T {
    values
        .remove(name)
        .and_then(T::from_value)
        .unwrap_or(default)
}

#[macro_export]
macro_rules! options {
    ($(
        $comment:literal
        $name:ident : $kind:ty = $default:expr
    ),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Options {
            $(pub $name: $kind,)*
        }

        #[must_use]
        pub fn options() -> &'static Options {
            static LOADED: ::std::sync::OnceLock<Options> = ::std::sync::OnceLock::new();
            LOADED.get_or_init(|| {
                #[allow(unused_mut, unused_variables)]
                let mut values = $crate::inner::read_options();
                Options {
                    $(
                        $name: $crate::inner::take_option::<$kind>(
                            &mut values,
                            ::core::stringify!($name),
                            $crate::inner::option_default::<$kind>($default),
                        ),
                    )*
                }
            })
        }

        const _: () = {
            #[unsafe(export_name = "xo1:options")]
            pub extern "C" fn call() {
                $crate::inner::describe_options(|| {
                    ::std::vec![
                        $(
                            $crate::inner::option_entry::<$kind>(
                                ::core::stringify!($name),
                                $comment,
                                $crate::inner::option_default::<$kind>($default),
                            ),
                        )*
                    ]
                });
            }
        };
    };
}
