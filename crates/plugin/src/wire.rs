use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Write};

use xo_contract::{Ask, Happening, Order, Question, Reply, Verdict, WIRE};

thread_local! {
    static SERVER: RefCell<Option<File>> = const { RefCell::new(None) };
}

fn with_server<T>(work: impl FnOnce(&mut File) -> io::Result<T>) -> T {
    let done = SERVER.with_borrow_mut(|server| {
        let server = match server {
            Some(server) => server,
            None => server.insert(File::options().read(true).write(true).open(WIRE)?),
        };
        work(server)
    });
    match done {
        Ok(done) => done,
        Err(error) => {
            eprintln!("the plugin lost the server: {error}");
            std::process::exit(1)
        }
    }
}

fn receive<T: serde::de::DeserializeOwned>(server: &mut File) -> io::Result<T> {
    let mut length = [0; 4];
    server.read_exact(&mut length)?;
    let mut message = vec![0; u32::from_le_bytes(length) as usize];
    server.read_exact(&mut message)?;
    xo_contract::read(&message).ok_or_else(|| io::Error::other("unknown message"))
}

fn send(server: &mut File, ask: &Ask) -> io::Result<()> {
    let message = xo_contract::write(ask).ok_or_else(|| io::Error::other("too long a message"))?;
    server.write_all(&message)
}

pub(crate) fn happening() -> Happening {
    with_server(receive)
}

pub(crate) fn order(order: Order) {
    with_server(|server| send(server, &Ask::Order(order)));
}

pub(crate) fn ask(question: Question) -> Reply {
    with_server(|server| {
        send(server, &Ask::Question(question))?;
        receive(server)
    })
}

pub(crate) fn decide(verdict: Verdict) {
    with_server(|server| send(server, &Ask::Verdict(verdict)));
}
