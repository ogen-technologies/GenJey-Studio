//! Simultaneously feed and drain the subprocess. Either pipe may fill before
//! the other moves. Short nonblocking polls keep cancellation independent of
//! FFmpeg, with no background reader/writer thread to strand on error.
use crate::{MEDIA_BLOCK_FRAMES as BLOCK, VerifiedWav, error, window::checkpoint};
use std::{
    io::{self, Read, Write},
    ops::Range,
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const FRAME: usize = 8;
const FAILED: &str = "Échec de l’étirement, vérifiez FFmpeg et son filtre rubberband";

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn nonblocking(pipe: &impl AsRawFd) -> Result<(), String> {
    let fd = pipe.as_raw_fd();
    // SAFETY: the caller owns this open pipe. fcntl only changes that end's
    // file status flags. Neither command dereferences a user-space pointer.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(error(FAILED, io::Error::last_os_error()));
        }
    }
    Ok(())
}

fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

pub(super) struct Output<F> {
    pub expected: usize,
    pub timeout: Duration,
    pub emit: F,
}

pub(super) fn exchange(
    mut command: Command,
    reader: &mut VerifiedWav,
    rate: u32,
    mut range: Range<usize>,
    cancel: &AtomicBool,
    output: Output<impl FnMut(&[[f32; 2]]) -> Result<(), String>>,
) -> Result<(), String> {
    let Output {
        expected,
        timeout,
        mut emit,
    } = output;
    let mut produced = 0;
    // Once encoded into the pending input bytes, this page is also available
    // to stage validated output, even while the child is still accepting input.
    let mut frames = [[0.0; 2]; BLOCK];
    let started = Instant::now();
    let mut child = Process(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| error(FAILED, e))?,
    );
    let mut stdin = child.0.stdin.take();
    let mut stdout = child.0.stdout.take().ok_or(FAILED)?;
    nonblocking(stdin.as_ref().ok_or(FAILED)?)?;
    nonblocking(&stdout)?;
    let mut input = [0u8; BLOCK * FRAME];
    let mut pending = 0..0;
    let mut output = [0u8; BLOCK * FRAME];
    let mut leftover = 0;
    let mut eof = false;
    loop {
        checkpoint(cancel)?;
        if started.elapsed() >= timeout {
            return Err("Délai maximal d’étirement dépassé".into());
        }
        if pending.is_empty() && range.is_empty() {
            stdin.take(); // FFmpeg must see EOF to flush the last window.
        }
        if eof {
            if stdin.is_some() || leftover != 0 || produced != expected {
                return Err("Sortie PCM de l’étirement incomplète".into());
            }
            if let Some(status) = child.0.try_wait().map_err(|e| error(FAILED, e))? {
                if !status.success() {
                    return Err(error(FAILED, status));
                }
                return Ok(());
            }
        }
        let mut fds = [
            libc::pollfd {
                fd: stdin.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLOUT,
                revents: 0,
            },
            libc::pollfd {
                fd: if eof { -1 } else { stdout.as_raw_fd() },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: fds is writable for exactly fds.len() pollfd entries. A
        // negative fd disables that slot. The descriptors remain open here.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 10) };
        if ready < 0 {
            let e = io::Error::last_os_error();
            if retry(&e) {
                continue;
            }
            return Err(error(FAILED, e));
        }
        if fds[0].revents != 0
            && let Some(sink) = &mut stdin
        {
            if pending.is_empty() {
                let end = range.end.min(range.start + BLOCK);
                let samples = &mut frames[..end - range.start];
                reader.read_block(rate, range.start, false, samples, cancel)?;
                range.start = end;
                pending = 0..samples.len() * FRAME;
                for (bytes, sample) in input
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(samples.iter().flatten())
                {
                    *bytes = sample.to_le_bytes();
                }
            }
            match sink.write(&input[pending.clone()]) {
                Ok(0) => return Err(FAILED.into()),
                Ok(n) => pending.start += n,
                Err(e) if retry(&e) => (),
                Err(e) => return Err(error(FAILED, e)),
            }
        }
        if fds[1].revents != 0 {
            match stdout.read(&mut output[leftover..]) {
                Ok(0) => eof = true,
                Ok(n) => {
                    let end = leftover + n;
                    let (pairs, rest) = output[..end].as_chunks::<FRAME>();
                    if pairs.len() > expected - produced {
                        return Err("Sortie PCM de l’étirement trop longue".into());
                    }
                    for (slot, &[a, b, c, d, e, f, g, h]) in frames.iter_mut().zip(pairs) {
                        let frame = [
                            f32::from_le_bytes([a, b, c, d]),
                            f32::from_le_bytes([e, f, g, h]),
                        ];
                        if !frame[0].is_finite() || !frame[1].is_finite() {
                            return Err("Échantillon non fini après étirement".into());
                        }
                        *slot = frame;
                    }
                    if !pairs.is_empty() {
                        checkpoint(cancel)?;
                        emit(&frames[..pairs.len()])?;
                        produced += pairs.len();
                    }
                    leftover = rest.len();
                    output.copy_within(end - leftover..end, 0);
                }
                Err(e) if retry(&e) => (),
                Err(e) => return Err(error(FAILED, e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::verified_signal;
    use std::{sync::atomic::Ordering, thread};

    fn discard(_: &[[f32; 2]]) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn stalled_child_is_cancelled_or_times_out_even_with_full_pipes() {
        let frames = vec![[0.; 2]; 16_384];
        let (_dir, mut reader) = verified_signal(8_000, &frames);
        let cancel = AtomicBool::new(false);
        let mut stall = |timeout| {
            let mut command = Command::new("/usr/bin/sleep");
            command.arg("5");
            exchange(
                command,
                &mut reader,
                8_000,
                0..frames.len(),
                &cancel,
                Output {
                    expected: frames.len(),
                    timeout,
                    emit: discard,
                },
            )
            .unwrap_err()
        };
        let started = Instant::now();
        assert!(stall(Duration::from_millis(40)).contains("Délai"));
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(40));
                cancel.store(true, Ordering::Release);
            });
            assert!(stall(Duration::from_secs(3)).contains("annulée"));
        });
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn mismatched_or_failed_process_output_is_never_published() {
        let (_dir, mut reader) = verified_signal(8_000, &[[0.; 2]; 32]);
        let cancel = AtomicBool::new(false);
        for (exe, expected) in [
            ("/usr/bin/cat", 31),
            ("/usr/bin/cat", 33),
            ("/usr/bin/false", 32),
        ] {
            let result = exchange(
                Command::new(exe),
                &mut reader,
                8_000,
                0..32,
                &cancel,
                Output {
                    expected,
                    timeout: Duration::from_secs(1),
                    emit: discard,
                },
            );
            assert!(result.is_err());
        }
    }
}
