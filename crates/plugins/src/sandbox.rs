use std::collections::VecDeque;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use wasmi::errors::HostError;
use wasmi::{
    Caller, Engine, Error, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc, TypedResumableCall, Val,
};
use xo_contract::{Ask, Happening, MAX_MESSAGE_BYTES, Order, Question, Reply, Verdict, WIRE};

use crate::plugin::PluginError;

pub const FUEL_PER_TICK: u64 = 50_000_000;
pub const MAX_ASKS_PER_TICK: u32 = 10_000;
pub const MAX_PLUGIN_MEMORY: usize = 64 * 1_024 * 1_024;
const WASI: &str = "wasi_snapshot_preview1";
const MAX_TABLE_ELEMENTS: usize = 65_536;
const MAX_UNREAD_BYTES: usize = 2 * MAX_MESSAGE_BYTES;
const MAX_LOG_BYTES: usize = 1_024;
const MAX_LOG_LINES_PER_TICK: u32 = 64;
const MAX_PIECES: u32 = 64;
const OUTPUT: i32 = 1;
const ERRORS: i32 = 2;
const ROOT: i32 = 3;
const SERVER: i32 = 4;
const DONE: i32 = 0;
const BAD_FILE: i32 = 8;
const INVALID: i32 = 28;
const NOT_FOUND: i32 = 44;
const REGULAR_FILE: u8 = 4;
const DIRECTORY: u8 = 3;

#[derive(Debug)]
struct Paused;

impl fmt::Display for Paused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the plugin waits for the server")
    }
}

impl HostError for Paused {}

#[derive(Debug)]
struct TooMuch;

impl fmt::Display for TooMuch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the plugin asked for too much in one tick")
    }
}

impl HostError for TooMuch {}

struct Desk {
    name: String,
    inbox: VecDeque<u8>,
    asked: Vec<u8>,
    limits: StoreLimits,
    asks_left: u32,
    log_lines_left: u32,
}

impl Desk {
    fn charge(&mut self) -> Result<(), Error> {
        let left = self.asks_left.checked_sub(1);
        self.asks_left = left.ok_or_else(|| Error::host(TooMuch))?;
        Ok(())
    }
}

type Guest<'a> = Caller<'a, Desk>;

pub(crate) trait Server {
    fn obey(&mut self, order: Order);
    fn answer(&mut self, question: &Question) -> Reply;
}

pub(crate) struct Sandbox {
    store: Store<Desk>,
    instance: Instance,
}

pub(crate) type Entry = TypedFunc<(), ()>;

impl Sandbox {
    pub(crate) fn open(engine: &Engine, module: &Module, name: &str) -> Result<Self, PluginError> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_PLUGIN_MEMORY)
            .instances(1)
            .memories(1)
            .tables(1)
            .table_elements(MAX_TABLE_ELEMENTS)
            .build();
        let desk = Desk {
            name: name.to_owned(),
            inbox: VecDeque::new(),
            asked: Vec::new(),
            limits,
            asks_left: MAX_ASKS_PER_TICK,
            log_lines_left: MAX_LOG_LINES_PER_TICK,
        };
        let mut store = Store::new(engine, desk);
        store.limiter(|desk| &mut desk.limits);
        store.set_fuel(FUEL_PER_TICK)?;
        let instance = linker(engine)?.instantiate_and_start(&mut store, module)?;
        let mut sandbox = Self { store, instance };
        if let Ok(prepare) = sandbox.entry("_initialize") {
            prepare.call(&mut sandbox.store, ())?;
        }
        sandbox.rest()?;
        Ok(sandbox)
    }

    pub(crate) fn rest(&mut self) -> Result<(), PluginError> {
        let desk = self.store.data_mut();
        desk.asks_left = MAX_ASKS_PER_TICK;
        desk.log_lines_left = MAX_LOG_LINES_PER_TICK;
        Ok(self.store.set_fuel(FUEL_PER_TICK)?)
    }

    pub(crate) fn entry(&self, name: &str) -> Result<Entry, PluginError> {
        Ok(self.instance.get_typed_func(&self.store, name)?)
    }

    pub(crate) fn call(
        &mut self,
        entry: Entry,
        happening: &Happening,
        server: &mut dyn Server,
    ) -> Result<Verdict, PluginError> {
        self.store.data_mut().inbox.clear();
        self.deliver(xo_contract::write(happening))?;
        let mut verdict = Verdict::Allow;
        let mut state = entry.call_resumable(&mut self.store, ())?;
        loop {
            let paused = match state {
                TypedResumableCall::Finished(()) => return Ok(verdict),
                TypedResumableCall::OutOfFuel(_) => return Err(PluginError::Stuck),
                TypedResumableCall::HostTrap(paused) => paused,
            };
            if paused.host_error().downcast_ref::<Paused>().is_none() {
                return Err(PluginError::Stopped(paused.host_error().to_string()));
            }
            let asked = std::mem::take(&mut self.store.data_mut().asked);
            match xo_contract::read(&asked).ok_or(PluginError::UnknownMessage)? {
                Ask::Order(order) => server.obey(order),
                Ask::Question(question) => {
                    let reply = server.answer(&question);
                    let reply = xo_contract::write(&reply);
                    self.deliver(reply.or_else(|| xo_contract::write(&Reply::Nothing)))?;
                }
                Ask::Verdict(decided) => verdict = decided,
            }
            state = paused.resume(&mut self.store, &[Val::I32(DONE)])?;
        }
    }

    fn deliver(&mut self, message: Option<Vec<u8>>) -> Result<(), PluginError> {
        let message = message.ok_or(PluginError::UnknownMessage)?;
        let length = u32::try_from(message.len()).map_err(|_| PluginError::UnknownMessage)?;
        let inbox = &mut self.store.data_mut().inbox;
        if inbox.len() + message.len() > MAX_UNREAD_BYTES {
            return Err(PluginError::Stuck);
        }
        inbox.extend(length.to_le_bytes());
        inbox.extend(message);
        Ok(())
    }
}

fn memory(guest: &Guest<'_>) -> Option<Memory> {
    guest.get_export("memory")?.into_memory()
}

fn load<const N: usize>(guest: &Guest<'_>, at: u32) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let memory = memory(guest)?;
    memory
        .read(guest, usize::try_from(at).ok()?, &mut bytes)
        .ok()?;
    Some(bytes)
}

fn save(guest: &mut Guest<'_>, at: u32, bytes: &[u8]) -> Option<()> {
    let memory = memory(guest)?;
    memory.write(guest, usize::try_from(at).ok()?, bytes).ok()
}

fn pieces(guest: &Guest<'_>, at: u32, count: u32) -> Option<Vec<(u32, usize)>> {
    let read = |index: u32| {
        let [a, b, c, d, e, f, g, h] = load(guest, at.checked_add(index * 8)?)?;
        let length = u32::from_le_bytes([e, f, g, h]);
        Some((
            u32::from_le_bytes([a, b, c, d]),
            usize::try_from(length).ok()?,
        ))
    };
    let count = Some(count).filter(|count| *count <= MAX_PIECES)?;
    (0..count).map(read).collect()
}

fn gather(guest: &Guest<'_>, at: u32, count: u32) -> Option<Vec<u8>> {
    let memory = memory(guest)?;
    let mut gathered = Vec::new();
    for (start, length) in pieces(guest, at, count)? {
        if gathered.len().checked_add(length)? > MAX_MESSAGE_BYTES {
            return None;
        }
        let start = usize::try_from(start).ok()?;
        let end = start.checked_add(length)?;
        gathered.extend_from_slice(memory.data(guest).get(start..end)?);
    }
    Some(gathered)
}

fn fd_write(
    mut guest: Guest<'_>,
    file: i32,
    at: u32,
    count: u32,
    written: u32,
) -> Result<i32, Error> {
    let Some(message) = gather(&guest, at, count) else {
        return Ok(INVALID);
    };
    guest.data_mut().charge()?;
    let length = u32::try_from(message.len()).unwrap_or_default();
    if save(&mut guest, written, &length.to_le_bytes()).is_none() {
        return Ok(INVALID);
    }
    match file {
        SERVER => {
            guest.data_mut().asked = message;
            Err(Error::host(Paused))
        }
        OUTPUT | ERRORS => {
            let shown = message.get(..MAX_LOG_BYTES).unwrap_or(&message);
            let text = String::from_utf8_lossy(shown);
            let text = text.trim_end();
            let desk = guest.data_mut();
            if !text.is_empty() && desk.log_lines_left > 0 {
                desk.log_lines_left -= 1;
                tracing::info!(plugin = desk.name, "{}", text.escape_debug());
            }
            Ok(DONE)
        }
        _ => Ok(BAD_FILE),
    }
}

fn fd_read(mut guest: Guest<'_>, file: i32, at: u32, count: u32, read: u32) -> i32 {
    if file != SERVER {
        return BAD_FILE;
    }
    let Some(pieces) = pieces(&guest, at, count) else {
        return INVALID;
    };
    let mut total = 0_u32;
    for (start, length) in pieces {
        let inbox = &mut guest.data_mut().inbox;
        let length = length.min(inbox.len());
        let bytes: Vec<u8> = inbox.drain(..length).collect();
        if save(&mut guest, start, &bytes).is_none() {
            return INVALID;
        }
        total = total.saturating_add(u32::try_from(length).unwrap_or_default());
    }
    save(&mut guest, read, &total.to_le_bytes()).map_or(INVALID, |()| DONE)
}

fn linker(engine: &Engine) -> Result<Linker<Desk>, Error> {
    let mut linker = Linker::new(engine);
    let done = |saved: Option<()>| saved.map_or(INVALID, |()| DONE);
    linker.func_wrap(WASI, "fd_write", fd_write)?;
    linker.func_wrap(WASI, "fd_read", fd_read)?;
    linker.func_wrap(WASI, "fd_close", |_: i32| DONE)?;
    linker.func_wrap(
        WASI,
        "path_open",
        move |mut guest: Guest<'_>,
              _: i32,
              _: i32,
              path: u32,
              length: u32,
              _: i32,
              _: i64,
              _: i64,
              _: i32,
              file: u32| {
            const NAME: usize = WIRE.len() - 1;
            let is_wire = usize::try_from(length) == Ok(NAME)
                && load::<NAME>(&guest, path).is_some_and(|name| WIRE.as_bytes()[1..] == name);
            if is_wire {
                done(save(&mut guest, file, &SERVER.to_le_bytes()))
            } else {
                NOT_FOUND
            }
        },
    )?;
    linker.func_wrap(
        WASI,
        "fd_prestat_get",
        move |mut guest: Guest<'_>, file: i32, at: u32| match file {
            ROOT => done(save(&mut guest, at, &[0, 0, 0, 0, 1, 0, 0, 0])),
            _ => BAD_FILE,
        },
    )?;
    linker.func_wrap(
        WASI,
        "fd_prestat_dir_name",
        move |mut guest: Guest<'_>, file: i32, at: u32, _: u32| match file {
            ROOT => done(save(&mut guest, at, b"/")),
            _ => BAD_FILE,
        },
    )?;
    linker.func_wrap(
        WASI,
        "fd_fdstat_get",
        move |mut guest: Guest<'_>, file: i32, at: u32| {
            let mut status = [u8::MAX; 24];
            status[..8].fill(0);
            status[0] = match file {
                ROOT => DIRECTORY,
                0..=SERVER => REGULAR_FILE,
                _ => return BAD_FILE,
            };
            done(save(&mut guest, at, &status))
        },
    )?;
    for name in ["environ_sizes_get", "args_sizes_get"] {
        linker.func_wrap(
            WASI,
            name,
            move |mut guest: Guest<'_>, count: u32, bytes: u32| {
                let count = save(&mut guest, count, &[0; 4]);
                done(count.and_then(|()| save(&mut guest, bytes, &[0; 4])))
            },
        )?;
    }
    for name in ["environ_get", "args_get"] {
        linker.func_wrap(WASI, name, |_: u32, _: u32| DONE)?;
    }
    linker.func_wrap(
        WASI,
        "clock_time_get",
        move |mut guest: Guest<'_>, _: i32, _: i64, at: u32| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let nanos = now.map_or(0, |now| now.as_nanos());
            let nanos = u64::try_from(nanos).unwrap_or_default();
            done(save(&mut guest, at, &nanos.to_le_bytes()))
        },
    )?;
    linker.func_wrap(
        WASI,
        "random_get",
        move |mut guest: Guest<'_>, at: u32, length: u32| -> Result<i32, Error> {
            guest.data_mut().charge()?;
            let length = usize::try_from(length).unwrap_or(usize::MAX);
            let mut bytes = vec![0; length.min(MAX_MESSAGE_BYTES)];
            if bytes.len() < length || getrandom::fill(&mut bytes).is_err() {
                return Ok(INVALID);
            }
            Ok(done(save(&mut guest, at, &bytes)))
        },
    )?;
    linker.func_wrap(WASI, "proc_exit", |status: i32| -> Result<(), Error> {
        Err(Error::i32_exit(status))
    })?;
    Ok(linker)
}
