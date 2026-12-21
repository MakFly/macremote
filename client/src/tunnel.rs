//! SSH tunnel to the agent: runs Windows OpenSSH
//! `ssh -N -L 127.0.0.1:<local>:127.0.0.1:<remote> <host>`, so it uses the
//! user's ~/.ssh/config and keys. The agent only listens on the Mac's
//! loopback, so SSH is what authenticates and encrypts the session.

use std::io::{self, BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Tunnel {
    child: Child,
    pub local_port: u16,
}

impl Tunnel {
    pub fn open(host: &str, remote_port: u16) -> io::Result<Tunnel> {
        let local_port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let forward = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");
        let mut child = Command::new("ssh")
            .args([
                "-N",
                "-o", "BatchMode=yes",
                "-o", "ExitOnForwardFailure=yes",
                "-o", "ServerAliveInterval=5",
                "-o", "ServerAliveCountMax=3",
                "-o", "IPQoS=lowdelay",
                "-L", &forward,
                host,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("impossible de lancer ssh : {e}")))?;
        kill_with_this_process(&child);

        // Wait until ssh is authenticated and the local end of the forward listens.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = child.try_wait()? {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                return Err(io::Error::other(format!("ssh s'est arrêté ({status}) : {}", err.trim())));
            }
            if TcpStream::connect(("127.0.0.1", local_port)).is_ok() {
                break;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                return Err(io::Error::new(io::ErrorKind::TimedOut, "tunnel SSH : délai dépassé"));
            }
            thread::sleep(Duration::from_millis(50));
        }

        // Keep draining ssh's stderr so it can never block on a full pipe.
        if let Some(err) = child.stderr.take() {
            thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    eprintln!("ssh: {line}");
                }
            });
        }
        eprintln!("tunnel SSH ouvert : 127.0.0.1:{local_port} -> {host}:127.0.0.1:{remote_port}");
        Ok(Tunnel { child, local_port })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Puts the child in a Job Object that is killed when this process exits,
/// even on a crash, so no orphan ssh.exe is left behind.
fn kill_with_this_process(child: &Child) {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        );
        h as usize
    });
    unsafe {
        AssignProcessToJobObject(job as _, child.as_raw_handle() as _);
    }
}
