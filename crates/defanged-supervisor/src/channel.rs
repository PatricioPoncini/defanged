//! Messages over the socket, with a time limit for each whole message.

use std::io::{self, ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use defanged_ipc::{DecodeError, RenderRequest, WorkerEvent};

use crate::Problem;

/// A request is a few bytes, so sending only blocks if the worker stopped reading.
const SEND_LIMIT: Duration = Duration::from_secs(1);

/// Stops reading at a fixed time. A limit per read would let the worker keep the
/// UI waiting forever by sending one byte at a time.
struct UntilDeadline<'a> {
    channel: &'a UnixStream,
    deadline: Instant,
}

impl Read for UntilDeadline<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        if self.channel.set_read_timeout(Some(remaining)).is_err() {
            // macOS refuses once the worker has exited, but its last message may
            // still be waiting. Read what is left without ever blocking.
            self.channel.set_nonblocking(true)?;
        }
        let mut channel = self.channel;
        channel.read(buffer).map_err(|error| match error.kind() {
            ErrorKind::WouldBlock => ErrorKind::TimedOut.into(),
            _ => error,
        })
    }
}

pub(crate) fn receive(channel: &UnixStream, limit: Duration) -> Result<WorkerEvent, Problem> {
    let deadline = Instant::now().checked_add(limit).ok_or(Problem::TimedOut)?;
    let mut reader = UntilDeadline { channel, deadline };
    match WorkerEvent::read_from(&mut reader) {
        Ok(Some(event)) => Ok(event),
        Err(DecodeError::Io(error)) if error.kind() == ErrorKind::TimedOut => {
            Err(Problem::TimedOut)
        }
        Ok(None) | Err(DecodeError::Truncated | DecodeError::Io(_)) => Err(Problem::Crashed),
        Err(_) => Err(Problem::BrokeProtocol),
    }
}

pub(crate) fn send(mut channel: &UnixStream, request: RenderRequest) -> Result<(), Problem> {
    channel
        .set_write_timeout(Some(SEND_LIMIT))
        .map_err(|_| Problem::Crashed)?;
    request
        .write_to(&mut channel)
        .map_err(|error| match error.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Problem::TimedOut,
            _ => Problem::Crashed,
        })
}

#[cfg(test)]
mod tests {
    use defanged_ipc::FailureCode;

    use super::*;

    /// The worker reports a failure and exits at once. The reason must arrive.
    #[test]
    fn receives_the_last_message_of_a_worker_that_exited() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let event = WorkerEvent::Failed(FailureCode::PasswordRequired);
        event.write_to(&mut theirs).unwrap();
        drop(theirs);
        let limit = Duration::from_secs(1);
        assert_eq!(receive(&ours, limit), Ok(event));
        assert_eq!(receive(&ours, limit), Err(Problem::Crashed));
    }
}
