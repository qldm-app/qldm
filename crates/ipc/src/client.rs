//! IPC client.

use std::fmt;
use std::fs::File;
use std::io;
use std::time::Duration;

use crate::{Answer, Call, Greeting, Hello, MAX_ANSWER, MAX_CALL, Outcome, Problem, Reply, Request, VERSION, Welcome};

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Refused(Problem),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Refused(p) => write!(f, "{p}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Io(e)
    }
}

pub struct Client {
    pipe: File,
    pub daemon: Welcome,
    next: u64,
}

impl Client {
    /// Returns `NotFound` immediately if the daemon is not running.
    #[cfg(windows)]
    pub fn connect(pipe_name: &str, program: &str, patience: Duration) -> Result<Client, Error> {
        let mut pipe = crate::pipe::connect(pipe_name, patience)?;
        crate::write(
            &mut pipe,
            &Hello {
                protocol: VERSION,
                client: program.into(),
            },
            MAX_CALL,
        )?;
        match crate::read(&mut pipe, MAX_ANSWER)? {
            Some(Greeting::Welcome(daemon)) => Ok(Client { pipe, daemon, next: 1 }),
            Some(Greeting::Error(p)) => Err(Error::Refused(p)),
            None => Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
        }
    }

    pub fn call(&mut self, request: Request) -> Result<Reply, Error> {
        let id = self.next;
        self.next += 1;
        crate::write(&mut self.pipe, &Call { id, request }, MAX_CALL)?;
        let answer: Answer =
            crate::read(&mut self.pipe, MAX_ANSWER)?.ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        if answer.id != id {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "an answer to another question").into());
        }
        match answer.outcome {
            Outcome::Ok(reply) => Ok(reply),
            Outcome::Error(p) => Err(Error::Refused(p)),
        }
    }
}
