//! Copies bytes from a `Storage` to a writer, reading and writing at the same time.
use crate::clock::{SOURCE, WRITE, timed};
use crate::io::Storage;
use std::io::{self, Write};
use std::{sync::mpsc, thread};

/// Copies `src[start..start+len]` into `out`, `bufs[0].len()` bytes at a time. A second thread
/// writes one chunk while this one reads and decrypts the next, so disk and CPU work overlap.
/// `step(bytes)` runs after each chunk is handed over; an error from it stops the copy.
/// A file of one chunk or less is copied in place: starting a thread would cost more than it saves.
pub(crate) fn pump<S: Storage, W: Write + Send>(
    src: &S,
    start: u64,
    len: u64,
    out: &mut W,
    bufs: &mut [Vec<u8>; 2],
    step: &mut dyn FnMut(u64) -> io::Result<()>,
) -> io::Result<()> {
    let [first, second] = bufs;
    let chunk = first.len();
    debug_assert!(chunk > 0 && chunk == second.len());
    if len <= chunk as u64 {
        let n = len as usize;
        if n > 0 {
            timed(&SOURCE, || src.read_at(start, &mut first[..n]))?;
            timed(&WRITE, || out.write_all(&first[..n]))?;
            step(len)?;
        }
        return Ok(());
    }

    // The buffers travel between the two threads as borrows, so they are never lost to an error.
    let (full_tx, full_rx) = mpsc::sync_channel::<(&mut [u8], usize)>(1);
    let (free_tx, free_rx) = mpsc::channel::<&mut [u8]>();
    let _ = free_tx.send(second.as_mut_slice());
    thread::scope(|scope| {
        // `Builder` reports a thread the system refuses to start; `Scope::spawn` would panic.
        let writer = thread::Builder::new().name("unrom-escrita".into()).spawn_scoped(scope, move || {
            for (buf, n) in full_rx {
                timed(&WRITE, || out.write_all(&buf[..n]))?;
                if free_tx.send(buf).is_err() {
                    break;
                }
            }
            io::Result::Ok(())
        })?;

        let (mut cur, mut done, mut read) = (Some(first.as_mut_slice()), 0, Ok(()));
        // Ends early only on an error here, or because the writer is gone and says why when joined.
        while done < len {
            let Some(buf) = cur.take() else { break };
            let n = (len - done).min(chunk as u64) as usize;
            if let Err(e) = timed(&SOURCE, || src.read_at(start + done, &mut buf[..n])) {
                read = Err(e);
                break;
            }
            if full_tx.send((buf, n)).is_err() {
                break;
            }
            done += n as u64;
            if let Err(e) = step(n as u64) {
                read = Err(e);
                break;
            }
            cur = free_rx.recv().ok();
        }
        drop(full_tx);
        let written = writer.join().unwrap_or_else(|_| Err(io::Error::other(t!("erro interno", "internal error"))));
        // The writer's error is the cause; a failed send here is only its symptom.
        written.and(read)?;
        match done == len {
            true => Ok(()),
            false => Err(io::Error::other(t!("erro interno", "internal error"))),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfs::tests::temp;
    use std::{sync::mpsc, thread, time::Duration};

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    fn bufs(chunk: usize) -> [Vec<u8>; 2] {
        [vec![0; chunk], vec![0; chunk]]
    }

    /// A deadlock must fail the test, not hang the whole run.
    fn within_10s(test: impl FnOnce() + Send + 'static) {
        let (done, wait) = mpsc::channel();
        thread::spawn(move || {
            test();
            let _ = done.send(());
        });
        match wait.recv_timeout(Duration::from_secs(10)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("pump travou"),
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("o teste falhou; veja a mensagem acima"),
        }
    }

    /// Takes `limit` bytes, then fails the way a full disk does.
    struct Full {
        got: Vec<u8>,
        limit: usize,
    }

    impl Write for Full {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.got.len() + b.len() > self.limit {
                return Err(io::Error::other("disco cheio"));
            }
            self.got.extend(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn copies_every_length_in_order() {
        within_10s(|| {
            let all = data(100);
            let file = temp(&all);
            let cases = [(0, 100, 7), (3, 14, 7), (3, 15, 7), (3, 1, 7), (3, 0, 7), (0, 100, 100), (0, 100, 1000)];
            for (start, len, chunk) in cases {
                let (mut out, mut steps) = (Vec::new(), Vec::new());
                let step = &mut |n| {
                    steps.push(n);
                    Ok(())
                };
                pump(&file, start, len, &mut out, &mut bufs(chunk), step).unwrap();
                assert_eq!(out, all[start as usize..(start + len) as usize], "{start}+{len} in {chunk}");
                assert_eq!(steps.iter().sum::<u64>(), len);
                assert!(steps.iter().all(|&n| 0 < n && n <= chunk as u64), "{steps:?}");
            }
        });
    }

    #[test]
    fn reading_goes_on_while_the_writer_is_busy() {
        within_10s(|| {
            /// Its first write only returns once the producer has handed over a second chunk.
            struct Waits(mpsc::Receiver<()>, Vec<u8>, bool);

            impl Write for Waits {
                fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                    if !std::mem::replace(&mut self.2, true) {
                        let wait = self.0.recv_timeout(Duration::from_secs(5));
                        wait.map_err(|_| io::Error::other("a leitura parou enquanto o disco escrevia"))?;
                    }
                    self.1.extend(b);
                    Ok(b.len())
                }

                fn flush(&mut self) -> io::Result<()> {
                    Ok(())
                }
            }

            let (second, saw_second) = mpsc::channel();
            let mut out = Waits(saw_second, Vec::new(), false);
            let mut calls = 0;
            let step = &mut |_| {
                calls += 1;
                if calls == 2 {
                    let _ = second.send(());
                }
                Ok(())
            };
            pump(&temp(&data(100)), 0, 100, &mut out, &mut bufs(10), step).unwrap();
            assert_eq!(out.1, data(100));
        });
    }

    #[test]
    fn writer_error_is_the_one_reported() {
        within_10s(|| {
            let mut out = Full { got: Vec::new(), limit: 20 };
            let e = pump(&temp(&data(1000)), 0, 1000, &mut out, &mut bufs(8), &mut |_| Ok(())).unwrap_err();
            assert_eq!(e.to_string(), "disco cheio");
            assert!(out.got.len() <= 20);
        });
    }

    #[test]
    fn stopping_returns_the_stop_after_the_handed_over_chunks_are_written() {
        within_10s(|| {
            let (mut out, mut calls) = (Vec::new(), 0);
            let step = &mut |_| {
                calls += 1;
                if calls == 3 { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
            };
            let e = pump(&temp(&data(1000)), 0, 1000, &mut out, &mut bufs(8), step).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::Interrupted);
            assert_eq!(out, data(1000)[..24]);
        });
    }

    #[test]
    fn short_source_is_an_error_and_does_not_hang() {
        within_10s(|| {
            let mut out = Vec::new();
            let e = pump(&temp(&data(20)), 0, 100, &mut out, &mut bufs(8), &mut |_| Ok(())).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData);
            assert_eq!(out, data(20)[..16]);
        });
    }

    #[test]
    fn buffers_are_reusable_after_an_error() {
        within_10s(|| {
            let file = temp(&data(100));
            let mut b = bufs(8);
            let mut full = Full { got: Vec::new(), limit: 10 };
            pump(&file, 0, 100, &mut full, &mut b, &mut |_| Ok(())).unwrap_err();
            let mut out = Vec::new();
            pump(&file, 0, 100, &mut out, &mut b, &mut |_| Ok(())).unwrap();
            assert_eq!(out, data(100));
            assert!(b.iter().all(|x| x.len() == 8));
        });
    }
}
