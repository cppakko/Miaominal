//! Real, isolated Linux server regression test. No existing display, system
//! credentials, external host or preconfigured VNC password is used.
#![cfg(target_os = "linux")]

use miaominal_vnc::{Input, Session, Status, Update, Updates};
use std::{
    fs::File,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    runtime::Handle,
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

struct Server {
    child: Child,
    display: String,
    port: u16,
    password: Zeroizing<String>,
    files: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        // Give the server a chance to remove its own X socket and lock.
        if matches!(self.child.try_wait(), Ok(None))
            && Command::new("kill")
                .arg("-TERM")
                .arg(self.child.id().to_string())
                .status()
                .is_ok_and(|s| s.success())
        {
            for _ in 0..40 {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn program<'a>(names: &[&'a str]) -> &'a str {
    let path = std::env::var_os("PATH").unwrap();
    names
        .iter()
        .copied()
        .find(|name| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        .expect("install TigerVNC server and tools")
}

fn feed(command: &mut Command, input: &[u8]) {
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    assert!(child.wait().unwrap().success());
}

impl Server {
    fn start() -> Self {
        let files = tempfile::tempdir().unwrap();
        let auth = files.path().join("Xauthority");
        let password_file = files.path().join("password");
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let display = (100..1000)
            .find(|id| {
                !Path::new(&format!("/tmp/.X11-unix/X{id}")).exists()
                    && !Path::new(&format!("/tmp/.X{id}-lock")).exists()
            })
            .map(|id| format!(":{id}"))
            .unwrap();

        // Use fresh test-only secrets. Neither appears in argv or test output.
        let mut bytes = Zeroizing::new([0u8; 20]);
        File::open("/dev/urandom")
            .unwrap()
            .read_exact(&mut *bytes)
            .unwrap();
        let password = Zeroizing::new(
            bytes[..4]
                .iter()
                .map(|n| format!("{n:02x}"))
                .collect::<String>(),
        );
        let cookie = Zeroizing::new(
            bytes[4..]
                .iter()
                .map(|n| format!("{n:02x}"))
                .collect::<String>(),
        );
        File::create(&auth).unwrap();
        feed(
            Command::new("xauth").arg("-f").arg(&auth).arg("-q"),
            format!("add {display} . {}\n", cookie.as_str()).as_bytes(),
        );
        feed(
            Command::new(program(&["tigervncpasswd", "vncpasswd"]))
                .arg("-f")
                .stdout(File::create(&password_file).unwrap()),
            format!("{}\n", password.as_str()).as_bytes(),
        );
        let child = Command::new(program(&["Xtigervnc", "Xvnc"]))
            .arg(&display)
            .args(["-localhost", "-nolisten", "tcp", "-noreset", "-auth"])
            .arg(auth)
            .args(["-SecurityTypes", "VncAuth", "-PasswordFile"])
            .arg(password_file)
            .args(["-geometry", "640x480", "-depth", "24", "-rfbport"])
            .arg(port.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            display,
            port,
            password,
            files,
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("DISPLAY", &self.display)
            .env("XAUTHORITY", self.files.path().join("Xauthority"));
        cmd
    }

    fn x(&self, program: &str, args: &[&str]) -> String {
        let out = self.command(program).args(args).output().unwrap();
        assert!(out.status.success(), "{program} failed");
        String::from_utf8(out.stdout).unwrap()
    }

    async fn verify_input(&self, session: &mut Session) {
        // Read only event types from the isolated X display. Wait for a
        // property notification so the observer is ready before sending input.
        let mut observer = tokio::process::Command::from(self.command("xev"))
            .args([
                "-root", "-event", "keyboard", "-event", "button", "-event", "property",
            ])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(observer.stdout.take().unwrap()).lines();
        loop {
            self.x("xsetroot", &["-name", "Miaominal VNC test"]);
            match timeout(Duration::from_millis(150), lines.next_line()).await {
                Ok(Ok(Some(line))) if line.starts_with("PropertyNotify ") => break,
                Ok(Ok(None) | Err(_)) => panic!("X event observer stopped"),
                _ => {}
            }
        }
        for down in [true, false] {
            session.send(Input::Key { keysym: 97, down }).unwrap();
        }
        for buttons in [1, 0] {
            session
                .send(Input::Pointer {
                    x: 21,
                    y: 17,
                    buttons,
                })
                .unwrap();
        }
        for kind in ["KeyPress ", "KeyRelease ", "ButtonPress ", "ButtonRelease "] {
            while !lines.next_line().await.unwrap().unwrap().starts_with(kind) {}
        }
        observer.kill().await.unwrap();
        let position = self.x("xdotool", &["getmouselocation", "--shell"]);
        assert!(position.lines().any(|line| line == "X=21"));
        assert!(position.lines().any(|line| line == "Y=17"));
    }

    fn connect(&self) -> (Session, Updates) {
        Session::direct(
            &Handle::current(),
            "127.0.0.1",
            self.port,
            self.password.clone(),
        )
        .unwrap()
    }
}

async fn picture(updates: &mut Updates, size: (u16, u16)) {
    loop {
        match updates.next().await.unwrap() {
            Update::State(Status::Failed(error)) => panic!("RFB failure {error:?}"),
            Update::State(Status::Closed) => panic!("premature disconnect"),
            Update::Image(f) if (f.width, f.height) == size => {
                let bgra = f.to_bgra();
                assert_eq!(bgra.len(), usize::from(size.0) * usize::from(size.1) * 4);
                assert!(bgra.chunks_exact(4).all(|p| p[3] == 255));
                return;
            }
            _ => {}
        }
    }
}

#[tokio::test]
#[ignore = "requires Linux TigerVNC, xauth, xrandr, xsetroot, xev and xdotool"]
async fn shared_desktop_input_resize_and_reconnect() {
    let mut server = Server::start();
    timeout(Duration::from_secs(40), async {
        // A socket may already exist while X is still initializing.
        while !server
            .command("xrandr")
            .arg("--current")
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(
                server.child.try_wait().unwrap().is_none(),
                "TigerVNC exited at startup"
            );
            sleep(Duration::from_millis(50)).await;
        }
        server.x(
            "xsetroot",
            &["-mod", "7", "13", "-bg", "#8091b1", "-fg", "#315021"],
        );
        let (mut first, mut a) = server.connect();
        picture(&mut a, (640, 480)).await;
        let (second, mut b) = server.connect();
        picture(&mut b, (640, 480)).await;
        server.verify_input(&mut first).await;
        server.x("xrandr", &["-s", "800x600"]);
        picture(&mut a, (800, 600)).await;
        picture(&mut b, (800, 600)).await;
        drop((first, second));
        for updates in [&mut a, &mut b] {
            loop {
                match updates.next().await {
                    Some(Update::Image(_)) => {}
                    Some(Update::State(Status::Closed)) => break,
                    _ => panic!("missing clean disconnect"),
                }
            }
        }
        let (_third, mut c) = server.connect();
        picture(&mut c, (800, 600)).await;
    })
    .await
    .expect("TigerVNC did not complete the test in time");
}
