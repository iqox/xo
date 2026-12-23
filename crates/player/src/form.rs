use std::collections::VecDeque;
use std::marker::PhantomData;
use std::ops::RangeInclusive;

use serde_json::{Value, json};
use xo_protocol::{FormAnswer, FormRequest, FormResponse, GamePacket};

use crate::level::{Control, PlayerId};
use crate::module::Module;

pub const MAX_PENDING_FORMS: usize = 8;
pub const BUSY_CLIENT_PATIENCE_TICKS: u64 = 200;

const TICKS_BETWEEN_ATTEMPTS: u64 = 10;

type Action<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send>;
type Submit<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>, PlayerId, Answers) + Send>;
type Accept<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>, PlayerId, bool) + Send>;

pub struct Menu<M: Module> {
    title: String,
    text: String,
    elements: Vec<Value>,
    buttons: Vec<Action<M>>,
    closed: Option<Action<M>>,
}

impl<M: Module> Menu<M> {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: String::new(),
            elements: Vec::new(),
            buttons: Vec::new(),
            closed: None,
        }
    }

    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    #[must_use]
    pub fn header(mut self, text: impl Into<String>) -> Self {
        self.elements.push(plain("header", text.into()));
        self
    }

    #[must_use]
    pub fn label(mut self, text: impl Into<String>) -> Self {
        self.elements.push(plain("label", text.into()));
        self
    }

    #[must_use]
    pub fn divider(mut self) -> Self {
        self.elements.push(plain("divider", String::new()));
        self
    }

    #[must_use]
    pub fn button(
        mut self,
        text: impl Into<String>,
        action: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) -> Self {
        self.elements.push(plain("button", text.into()));
        self.buttons.push(Box::new(action));
        self
    }

    #[must_use]
    pub fn button_with_image(
        mut self,
        text: impl Into<String>,
        image: &str,
        action: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) -> Self {
        let is_address = ["http:", "https:"]
            .iter()
            .any(|scheme| image.starts_with(scheme));
        let kind = if is_address { "url" } else { "path" };
        self.elements.push(json!({
            "type": "button",
            "text": text.into(),
            "image": { "type": kind, "data": image },
        }));
        self.buttons.push(Box::new(action));
        self
    }

    #[must_use]
    pub fn on_close(
        mut self,
        action: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) -> Self {
        self.closed = Some(Box::new(action));
        self
    }

    pub(crate) fn into_parts(self) -> (String, FormHandler<M>) {
        let json = json!({
            "type": "form",
            "title": self.title,
            "content": self.text,
            "elements": self.elements,
        });
        let handler = FormHandler::Menu {
            buttons: self.buttons,
            closed: self.closed,
        };
        (json.to_string(), handler)
    }
}

pub struct Confirm {
    title: String,
    text: String,
    accept: String,
    refuse: String,
}

impl Confirm {
    #[must_use]
    pub fn new(
        title: impl Into<String>,
        text: impl Into<String>,
        accept: impl Into<String>,
        refuse: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            accept: accept.into(),
            refuse: refuse.into(),
        }
    }

    pub(crate) fn into_json(self) -> String {
        let json = json!({
            "type": "modal",
            "title": self.title,
            "content": self.text,
            "button1": self.accept,
            "button2": self.refuse,
        });
        json.to_string()
    }
}

#[derive(Debug)]
pub struct Question<T> {
    index: usize,
    kind: PhantomData<fn() -> T>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Expected {
    Nothing,
    Text,
    Switch,
    Number { min: i32, max: i32 },
    Choice(usize),
}

pub struct Questions<M: Module> {
    title: String,
    elements: Vec<Value>,
    expected: Vec<Expected>,
    closed: Option<Action<M>>,
}

impl<M: Module> Questions<M> {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            elements: Vec::new(),
            expected: Vec::new(),
            closed: None,
        }
    }

    pub fn header(&mut self, text: impl Into<String>) {
        self.add::<()>(plain("header", text.into()), Expected::Nothing);
    }

    pub fn label(&mut self, text: impl Into<String>) {
        self.add::<()>(plain("label", text.into()), Expected::Nothing);
    }

    pub fn divider(&mut self) {
        self.add::<()>(plain("divider", String::new()), Expected::Nothing);
    }

    pub fn input(&mut self, text: impl Into<String>, default: &str) -> Question<String> {
        self.input_with_hint(text, "", default)
    }

    pub fn input_with_hint(
        &mut self,
        text: impl Into<String>,
        hint: &str,
        default: &str,
    ) -> Question<String> {
        let element = json!({
            "type": "input",
            "text": text.into(),
            "placeholder": hint,
            "default": default,
        });
        self.add(element, Expected::Text)
    }

    pub fn toggle(&mut self, text: impl Into<String>, default: bool) -> Question<bool> {
        let element = json!({ "type": "toggle", "text": text.into(), "default": default });
        self.add(element, Expected::Switch)
    }

    pub fn slider(&mut self, text: impl Into<String>, range: RangeInclusive<i32>) -> Question<i32> {
        let start = *range.start();
        self.slider_from(text, range, 1, start)
    }

    pub fn slider_from(
        &mut self,
        text: impl Into<String>,
        range: RangeInclusive<i32>,
        step: u16,
        default: i32,
    ) -> Question<i32> {
        let (start, end) = range.into_inner();
        let (min, max) = (start.min(end), start.max(end));
        let element = json!({
            "type": "slider",
            "text": text.into(),
            "min": min,
            "max": max,
            "step": step.max(1),
            "default": default.clamp(min, max),
        });
        self.add(element, Expected::Number { min, max })
    }

    pub fn dropdown<O: Into<String>>(
        &mut self,
        text: impl Into<String>,
        options: impl IntoIterator<Item = O>,
    ) -> Question<usize> {
        self.choice("dropdown", "options", text.into(), names(options))
    }

    pub fn steps<O: Into<String>>(
        &mut self,
        text: impl Into<String>,
        options: impl IntoIterator<Item = O>,
    ) -> Question<usize> {
        self.choice("step_slider", "steps", text.into(), names(options))
    }

    pub fn on_close(
        &mut self,
        action: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) {
        self.closed = Some(Box::new(action));
    }

    fn choice(
        &mut self,
        kind: &str,
        list: &str,
        text: String,
        options: Vec<String>,
    ) -> Question<usize> {
        let expected = Expected::Choice(options.len());
        let element = json!({ "type": kind, "text": text, "default": 0, list: options });
        self.add(element, expected)
    }

    fn add<T>(&mut self, element: Value, expected: Expected) -> Question<T> {
        let index = self.elements.len();
        self.elements.push(element);
        self.expected.push(expected);
        Question {
            index,
            kind: PhantomData,
        }
    }

    pub(crate) fn into_parts(self, submit: Submit<M>) -> (String, FormHandler<M>) {
        let json = json!({
            "type": "custom_form",
            "title": self.title,
            "content": self.elements,
        });
        let handler = FormHandler::Questions {
            expected: self.expected,
            submit,
            closed: self.closed,
        };
        (json.to_string(), handler)
    }
}

pub trait Answer: Default {
    fn from_value(value: &Value) -> Option<Self>;
}

impl Answer for String {
    fn from_value(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }
}

impl Answer for bool {
    fn from_value(value: &Value) -> Option<Self> {
        value.as_bool()
    }
}

impl Answer for i32 {
    fn from_value(value: &Value) -> Option<Self> {
        let number = value.as_f64().filter(|number| number.fract() == 0.0)?;
        let is_inside = (f64::from(Self::MIN)..=f64::from(Self::MAX)).contains(&number);
        is_inside.then_some(number as Self)
    }
}

impl Answer for usize {
    fn from_value(value: &Value) -> Option<Self> {
        i32::from_value(value).and_then(|index| Self::try_from(index).ok())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answers(Vec<Value>);

impl Answers {
    #[must_use]
    pub fn get<T: Answer>(&self, question: &Question<T>) -> T {
        self.0
            .get(question.index)
            .and_then(T::from_value)
            .unwrap_or_default()
    }

    fn parse(json: &str, expected: &[Expected]) -> Option<Self> {
        let values: Vec<Value> = serde_json::from_str(json).ok()?;
        let asked = expected.iter().filter(|kind| **kind != Expected::Nothing);
        let has_labels = values.len() == expected.len();
        if !has_labels && values.len() != asked.count() {
            return None;
        }
        let mut values = values.into_iter();
        let answers = expected.iter().map(|kind| {
            if *kind == Expected::Nothing {
                if has_labels {
                    values.next();
                }
                return Some(Value::Null);
            }
            values.next().filter(|value| kind.accepts(value))
        });
        answers.collect::<Option<Vec<Value>>>().map(Self)
    }
}

impl Expected {
    fn accepts(self, value: &Value) -> bool {
        match self {
            Self::Nothing => true,
            Self::Text => value.is_string(),
            Self::Switch => value.is_boolean(),
            Self::Number { min, max } => {
                i32::from_value(value).is_some_and(|number| (min..=max).contains(&number))
            }
            Self::Choice(count) => usize::from_value(value).is_some_and(|index| index < count),
        }
    }
}

pub(crate) enum FormHandler<M: Module> {
    Menu {
        buttons: Vec<Action<M>>,
        closed: Option<Action<M>>,
    },
    Confirm(Accept<M>),
    Questions {
        expected: Vec<Expected>,
        submit: Submit<M>,
        closed: Option<Action<M>>,
    },
}

impl<M: Module> FormHandler<M> {
    pub(crate) fn run(
        self,
        module: &mut M,
        level: &mut Control<'_, M>,
        id: PlayerId,
        answer: Option<&str>,
    ) {
        let closed = match self {
            Self::Menu { buttons, closed } => {
                let pressed: Option<usize> =
                    answer.and_then(|json| serde_json::from_str(json).ok());
                let action = pressed.and_then(|index| buttons.into_iter().nth(index));
                action.or(closed)
            }
            Self::Confirm(accept) => {
                let is_accepted = answer.and_then(|json| serde_json::from_str(json).ok());
                accept(module, level, id, is_accepted.unwrap_or(false));
                return;
            }
            Self::Questions {
                expected,
                submit,
                closed,
            } => {
                if let Some(answers) = answer.and_then(|json| Answers::parse(json, &expected)) {
                    submit(module, level, id, answers);
                    return;
                }
                closed
            }
        };
        if let Some(action) = closed {
            action(module, level, id);
        }
    }
}

fn plain(kind: &str, text: String) -> Value {
    json!({ "type": kind, "text": text })
}

fn names<O: Into<String>>(options: impl IntoIterator<Item = O>) -> Vec<String> {
    let mut names: Vec<String> = options.into_iter().map(Into::into).collect();
    if names.is_empty() {
        names.push(String::new());
    }
    names
}

#[derive(Debug)]
struct OpenForm {
    request: FormRequest,
    gives_up_at: u64,
    retry_at: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct FormQueue {
    open: Option<OpenForm>,
    waiting: VecDeque<FormRequest>,
}

impl FormQueue {
    pub(crate) fn open(&self) -> Option<&FormRequest> {
        self.open.as_ref().map(|form| &form.request)
    }

    pub(crate) fn has_room(&self) -> bool {
        self.waiting.len() + usize::from(self.open.is_some()) < MAX_PENDING_FORMS
    }

    pub(crate) fn add(&mut self, request: FormRequest, now: u64, out: &mut Vec<GamePacket>) {
        self.waiting.push_back(request);
        self.show_next(now, out);
    }

    pub(crate) fn answer(
        &mut self,
        response: FormResponse,
        now: u64,
        out: &mut Vec<GamePacket>,
    ) -> Option<(u32, Option<String>)> {
        let form = self
            .open
            .as_mut()
            .filter(|form| form.request.id == response.id)?;
        let answer = match response.answer {
            FormAnswer::Busy if now < form.gives_up_at => {
                form.retry_at = Some(now + TICKS_BETWEEN_ATTEMPTS);
                return None;
            }
            FormAnswer::Busy | FormAnswer::Closed => None,
            FormAnswer::Submitted(json) => Some(json),
        };
        self.open = None;
        self.show_next(now, out);
        Some((response.id, answer))
    }

    pub(crate) fn retry(&mut self, now: u64, out: &mut Vec<GamePacket>) {
        if let Some(form) = &mut self.open
            && form.retry_at.take_if(|retry_at| *retry_at <= now).is_some()
        {
            out.push(GamePacket::FormRequest(form.request.clone()));
        }
    }

    pub(crate) fn close(&mut self, out: &mut Vec<GamePacket>) -> Vec<u32> {
        let open = self.open.take().map(|form| form.request);
        if open.is_some() {
            out.push(GamePacket::CloseForms);
        }
        let waiting = std::mem::take(&mut self.waiting);
        let closed = open.into_iter().chain(waiting);
        closed.map(|request| request.id).collect()
    }

    fn show_next(&mut self, now: u64, out: &mut Vec<GamePacket>) {
        if self.open.is_none()
            && let Some(request) = self.waiting.pop_front()
        {
            out.push(GamePacket::FormRequest(request.clone()));
            self.open = Some(OpenForm {
                request,
                gives_up_at: now + BUSY_CLIENT_PATIENCE_TICKS,
                retry_at: None,
            });
        }
    }
}
