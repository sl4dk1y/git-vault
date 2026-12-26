//! Lifetime control for system Git. The group/job belongs only to this invocation.
use std::{
    io,
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

pub(super) struct ManagedChild {
    pub(super) child: Child,
    group: platform::Group,
    terminated: bool,
}

pub(super) fn spawn(command: &mut Command) -> io::Result<ManagedChild> {
    let (child, group) = platform::spawn(command)?;
    Ok(ManagedChild {
        child,
        group,
        terminated: false,
    })
}

impl ManagedChild {
    pub(super) fn exited(&mut self) -> io::Result<bool> {
        platform::exited(&mut self.child)
    }

    pub(super) fn terminate_group(&mut self) -> io::Result<()> {
        if !self.terminated {
            let exited = platform::exited(&mut self.child).unwrap_or(false);
            self.group.terminate(exited)?;
            self.terminated = true;
        }
        Ok(())
    }

    pub(super) fn reap(&mut self, timeout: Duration) -> io::Result<ExitStatus> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if start.elapsed() >= timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Git process cleanup timed out",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        let _ = self.terminate_group();
        // Never block indefinitely on a process stuck in the kernel.
        let _ = self.reap(Duration::from_secs(2));
    }
}

/// Poll both pipes without background reader threads. Descendants that escape
/// containment cannot keep the caller blocked on an inherited pipe.
pub(super) struct PipeReader<R> {
    reader: R,
    output: Vec<u8>,
    truncated: bool,
    done: bool,
}

impl<R: platform::Pipe> PipeReader<R> {
    pub(super) fn new(reader: R) -> io::Result<Self> {
        platform::prepare(&reader)?;
        Ok(Self {
            reader,
            output: Vec::new(),
            truncated: false,
            done: false,
        })
    }

    pub(super) fn poll(&mut self) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        let mut buffer = [0u8; 64 * 1024];
        match platform::read(&mut self.reader, &mut buffer)? {
            None => Ok(false),
            Some(0) => {
                self.done = true;
                Ok(true)
            }
            Some(n) => {
                let retain = n.min(super::MAX_CAPTURE_BYTES.saturating_sub(self.output.len()));
                self.output.extend_from_slice(&buffer[..retain]);
                self.truncated |= retain < n;
                Ok(true)
            }
        }
    }

    pub(super) fn done(&self) -> bool {
        self.done
    }

    pub(super) fn finish(self) -> (Vec<u8>, bool) {
        (self.output, self.truncated)
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        io::Read,
        os::unix::{io::AsRawFd, process::CommandExt},
    };

    pub(crate) trait Pipe: Read + AsRawFd {}
    impl<T: Read + AsRawFd> Pipe for T {}

    pub(super) fn prepare<T: Pipe>(reader: &T) -> io::Result<()> {
        // SAFETY: fcntl operates on the live pipe owned by reader.
        let fd = reader.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn read<T: Pipe>(reader: &mut T, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        match reader.read(buffer) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) struct Group(libc::pid_t);

    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        command.process_group(0);
        let child = command.spawn()?;
        let group = Group(child.id() as libc::pid_t);
        Ok((child, group))
    }

    pub(super) fn exited(child: &mut Child) -> io::Result<bool> {
        // WNOWAIT keeps the leader's PID reserved until the group is signalled.
        // SAFETY: info points to initialized writable storage for waitid.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            if libc::waitid(
                libc::P_PID,
                child.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            ) != 0
            {
                return Err(io::Error::other(format!(
                    "waitid: {}",
                    io::Error::last_os_error()
                )));
            }
            Ok(info.si_pid() != 0)
        }
    }

    impl Group {
        pub(super) fn terminate(&self, exited: bool) -> io::Result<()> {
            // SAFETY: the positive PID was created as a new group leader and
            // remains unreaped until after this signal.
            if unsafe { libc::kill(-self.0, libc::SIGKILL) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            // Darwin reports EPERM for a group containing only its zombie
            // leader. A live, unsignalable descendant remains a limitation.
            #[cfg(target_os = "macos")]
            if exited && error.raw_os_error() == Some(libc::EPERM) {
                return Ok(());
            }
            #[cfg(not(target_os = "macos"))]
            let _ = exited;
            if error.raw_os_error() == Some(libc::ESRCH) {
                Ok(())
            } else {
                Err(io::Error::other(format!("kill group: {error}")))
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject,
            },
            Threading::{CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };

    use std::io::Read;
    use windows_sys::Win32::{Foundation::ERROR_BROKEN_PIPE, System::Pipes::PeekNamedPipe};

    pub(crate) trait Pipe: Read + AsRawHandle {}
    impl<T: Read + AsRawHandle> Pipe for T {}

    pub(super) fn prepare<T: Pipe>(_: &T) -> io::Result<()> {
        Ok(())
    }

    pub(super) fn read<T: Pipe>(reader: &mut T, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        let mut available = 0;
        // SAFETY: the pipe handle is live and no other reader consumes it.
        let ok = unsafe {
            PeekNamedPipe(
                reader.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                Ok(Some(0))
            } else {
                Err(error)
            };
        }
        if available == 0 {
            return Ok(None);
        }
        let limit = buffer.len().min(available as usize);
        reader.read(&mut buffer[..limit]).map(Some)
    }

    pub(super) struct Group(OwnedHandle);

    fn handle(raw: HANDLE) -> io::Result<OwnedHandle> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: the API returned a new owned handle.
            Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
        }
    }

    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        // Create the job before the process. The initial thread remains
        // suspended until assignment succeeds.
        let job = handle(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        command.creation_flags(CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        let setup = (|| {
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let snapshot = handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
            let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
            while found != 0 {
                if entry.th32OwnerProcessID == child.id() {
                    let thread = handle(unsafe {
                        OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID)
                    })?;
                    if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok(());
                }
                found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
            }
            Err(io::Error::other("suspended Git thread was not found"))
        })();
        if let Err(error) = setup {
            let _ = child.kill();
            let start = Instant::now();
            while child.try_wait().ok().flatten().is_none()
                && start.elapsed() < Duration::from_secs(2)
            {
                thread::sleep(Duration::from_millis(10));
            }
            return Err(error);
        }
        Ok((child, Group(job)))
    }

    pub(super) fn exited(child: &mut Child) -> io::Result<bool> {
        Ok(child.try_wait()?.is_some())
    }

    impl Group {
        pub(super) fn terminate(&self, _exited: bool) -> io::Result<()> {
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }
}
