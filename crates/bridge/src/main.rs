//! Runs inside the Proton prefix. The game reads its sign-in from the Windows
//! registry, protected with DPAPI, and only a Windows program can write that.
//!
//! The request arrives on stdin. The ticket is never in arguments, the
//! environment, a file or the output.

#[cfg(windows)]
mod registry;

#[cfg(windows)]
fn main() {
    use faro_ticket::{wipe, Request, OK, REQUEST_LIMIT};
    use std::io::Read;

    let mut input = Vec::with_capacity(REQUEST_LIMIT + 1);
    let read = std::io::stdin().take(REQUEST_LIMIT as u64 + 1).read_to_end(&mut input);
    let request = read.ok().and_then(|_| Request::decode(&input));
    wipe(&mut input);
    let result = match request {
        Some(Request::Store(ticket, region)) => registry::store(&ticket, region),
        Some(Request::Probe) => registry::probe(),
        Some(Request::Clear) => registry::clear(),
        None => Err("invalid request"),
    };
    match result {
        Ok(()) => println!("{OK}"),
        Err(reason) => {
            println!("faro-bridge: {reason}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("faro-bridge only runs under Windows or Wine");
    std::process::exit(2);
}
