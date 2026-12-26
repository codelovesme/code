// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The standard streams, taken for the protocol. The program that is debugged
//! runs in this process and prints as it always does, a linked module too, so
//! what this process calls its output is another stream from then on: one that
//! is read here. It has nothing to read.

use std::fs::File;
use std::io;

pub struct Streams {
    pub input: File,
    pub output: File,
    /// What the program prints, and what the protocol calls each.
    pub printed: Vec<(&'static str, File)>,
}

pub use sys::{close, take};

#[cfg(unix)]
mod sys {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd};

    fn check(result: i32) -> io::Result<RawFd> {
        match result {
            -1 => Err(io::Error::last_os_error()),
            result => Ok(result),
        }
    }

    /// Where `fd` leads, under a number that no program started from here
    /// gets.
    fn kept(fd: RawFd) -> io::Result<File> {
        // SAFETY: duplicating a number is always allowed; the new one is ours
        // alone.
        unsafe {
            Ok(File::from_raw_fd(check(libc::fcntl(
                fd,
                libc::F_DUPFD_CLOEXEC,
                3,
            ))?))
        }
    }

    fn lead(fd: RawFd, to: &File) -> io::Result<()> {
        // SAFETY: both are open; `fd` is one of the standard three.
        check(unsafe { libc::dup2(to.as_raw_fd(), fd) }).map(|_| ())
    }

    fn nothing() -> io::Result<File> {
        File::options().read(true).write(true).open("/dev/null")
    }

    pub fn take() -> io::Result<Streams> {
        let (input, output) = (kept(0)?, kept(1)?);
        lead(0, &nothing()?)?;
        let mut printed = Vec::new();
        for (category, fd) in [("stdout", 1), ("stderr", 2)] {
            let (from, to) = io::pipe()?;
            // SAFETY: the number is given up by its owner here.
            lead(fd, &unsafe { File::from_raw_fd(to.into_raw_fd()) })?;
            printed.push((category, unsafe { File::from_raw_fd(from.into_raw_fd()) }));
        }
        Ok(Streams {
            input,
            output,
            printed,
        })
    }

    /// Ends what the program prints: whoever reads it reaches the end.
    pub fn close() {
        if let Ok(nothing) = nothing() {
            let _ = lead(1, &nothing);
            let _ = lead(2, &nothing);
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, RawHandle};
    use std::sync::Mutex;

    const INPUT: u32 = -10i32 as u32;
    const OUTPUT: u32 = -11i32 as u32;
    const ERROR: u32 = -12i32 as u32;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> RawHandle;
        fn SetStdHandle(which: u32, handle: RawHandle) -> i32;
    }

    /// What the program prints to, until `close`.
    static PRINTING: Mutex<Vec<File>> = Mutex::new(Vec::new());

    /// The protocol's own: nothing else has the handle once it is replaced.
    fn kept(which: u32) -> File {
        // SAFETY: a standard handle, whose place another takes right after.
        unsafe { File::from_raw_handle(GetStdHandle(which)) }
    }

    fn lead(which: u32, to: &File) -> io::Result<()> {
        // SAFETY: `to` is open, and outlives its place there.
        match unsafe { SetStdHandle(which, to.as_raw_handle()) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    pub fn take() -> io::Result<Streams> {
        let (input, output) = (kept(INPUT), kept(OUTPUT));
        let nothing = File::options().read(true).write(true).open("NUL")?;
        lead(INPUT, &nothing)?;
        let mut printing = vec![nothing];
        let mut printed = Vec::new();
        for (category, which) in [("stdout", OUTPUT), ("stderr", ERROR)] {
            let (from, to) = io::pipe()?;
            // SAFETY: each handle is given up by its owner here.
            let to = unsafe { File::from_raw_handle(to.into_raw_handle()) };
            lead(which, &to)?;
            printing.push(to);
            printed.push((category, unsafe {
                File::from_raw_handle(from.into_raw_handle())
            }));
        }
        *PRINTING.lock().unwrap() = printing;
        Ok(Streams {
            input,
            output,
            printed,
        })
    }

    /// Ends what the program prints: whoever reads it reaches the end.
    pub fn close() {
        let mut printing = PRINTING.lock().unwrap();
        if let Some(nothing) = printing.first() {
            let _ = lead(OUTPUT, nothing);
            let _ = lead(ERROR, nothing);
        }
        printing.truncate(1);
    }
}
