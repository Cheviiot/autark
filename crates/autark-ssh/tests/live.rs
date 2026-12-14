//! Live integration test against a throwaway local OpenSSH server.
//!
//! Runs only when an `sshd` and `ssh-keygen` are present (Linux hosts); on
//! other environments the test returns early so `cargo test` stays portable.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use autark_core::AutarkPaths;
use autark_ssh::{
    AuthMethod, SshConfig, SshPaths, SshProfile, TunnelDef, block_on, connect_profile,
    connect_sftp, generate_key, run_tunnel,
};

struct SshdGuard {
    child: Child,
}

impl Drop for SshdGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

fn wait_port(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn spawn_sshd(root: &Path) -> Option<(SshdGuard, u16)> {
    let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"]
        .into_iter()
        .find(|p| Path::new(p).is_file())?;
    let ssh_keygen = ["/usr/bin/ssh-keygen", "/usr/sbin/ssh-keygen"]
        .into_iter()
        .find(|p| Path::new(p).is_file())?;
    let port = free_port();
    let host_key = root.join("host_key");
    let status = Command::new(ssh_keygen)
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&host_key)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let config = root.join("sshd_config");
    fs::write(
        &config,
        format!(
            "Port {port}\n\
             ListenAddress 127.0.0.1\n\
             HostKey {}\n\
             AuthorizedKeysFile {}\n\
             PidFile {}\n\
             StrictModes no\n\
             UsePAM no\n\
             PasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n\
             PubkeyAuthentication yes\n\
             PermitRootLogin no\n\
             Subsystem sftp internal-sftp\n\
             LogLevel ERROR\n",
            host_key.display(),
            root.join("authorized_keys").display(),
            root.join("sshd.pid").display(),
        ),
    )
    .ok()?;
    let stderr = fs::File::create(root.join("sshd.log")).ok()?;
    let child = Command::new(sshd)
        .args(["-D", "-e", "-f"])
        .arg(&config)
        .stderr(Stdio::from(stderr))
        .stdout(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .ok()?;
    let guard = SshdGuard { child };
    if !wait_port(port, Duration::from_secs(5)) {
        drop(guard);
        return None;
    }
    Some((guard, port))
}

fn username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| {
            let out = Command::new("id").arg("-un").output().expect("id -un");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        })
}

#[test]
fn live_ssh_sftp_and_tunnel() {
    let user = username();
    let base_tmp = std::env::temp_dir();
    let root = base_tmp.join(format!("autark-ssh-live-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    let Some((_guard, port)) = spawn_sshd(&root) else {
        eprintln!("skipping live SSH test: local sshd is unavailable");
        let _ = fs::remove_dir_all(&root);
        return;
    };

    let paths = AutarkPaths::new(root.join("usr"), root.join("home"));
    paths.ensure_base_dirs().unwrap();
    let sp = SshPaths::from_paths(&paths);
    sp.ensure().unwrap();

    let key = generate_key(&sp, "live").unwrap();
    fs::write(root.join("authorized_keys"), format!("{}\n", key.public_key)).unwrap();

    let profile = SshProfile {
        id: "p1".into(),
        name: "local".into(),
        host: "127.0.0.1".into(),
        port,
        user: user.clone(),
        auth: AuthMethod::Key,
        key: "live".into(),
    };
    let mut cfg = SshConfig::default();
    cfg.profiles.push(profile.clone());

    // connect + exec + TOFU known_hosts persistence
    block_on(async {
        let conn = connect_profile(&sp, &profile, None).await.expect("connect");
        let out = conn.exec("printf autark-ssh-ok").await.expect("exec");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "autark-ssh-ok");
        assert_eq!(out.exit_code, Some(0));
        conn.disconnect().await;
    });
    let known = fs::read_to_string(&sp.known_hosts).expect("known_hosts written");
    assert!(known.contains(&format!("[127.0.0.1]:{port}")));

    // SFTP roundtrip
    let remote_dir = root.join("remote");
    fs::create_dir_all(&remote_dir).unwrap();
    let local_src = root.join("local.txt");
    fs::write(&local_src, b"hello from autark\n").unwrap();
    let remote_file = remote_dir.join("uploaded.txt");
    let local_dst = root.join("downloaded.txt");
    block_on(async {
        let conn = connect_sftp(&sp, &profile, None).await.expect("sftp connect");
        let home = conn.home().await.expect("home");
        assert!(home.starts_with('/'));
        let uploaded = conn
            .upload(&local_src, remote_file.to_str().unwrap())
            .await
            .expect("upload");
        assert_eq!(uploaded, 18);
        let listing = conn.list(remote_dir.to_str().unwrap()).await.expect("list");
        assert!(
            listing.iter().any(|e| e.name == "uploaded.txt" && !e.is_dir),
            "listing missing upload: {listing:?}"
        );
        let downloaded = conn
            .download(remote_file.to_str().unwrap(), &local_dst)
            .await
            .expect("download");
        assert_eq!(downloaded, 18);
        assert_eq!(fs::read(&local_dst).unwrap(), b"hello from autark\n");
        let renamed = remote_dir.join("renamed.txt");
        conn.rename(remote_file.to_str().unwrap(), renamed.to_str().unwrap())
            .await
            .expect("rename");
        conn.remove(renamed.to_str().unwrap(), false)
            .await
            .expect("remove file");
        let sub = remote_dir.join("sub");
        conn.mkdir(sub.to_str().unwrap()).await.expect("mkdir");
        let listing = conn.list(remote_dir.to_str().unwrap()).await.expect("list2");
        assert!(listing.iter().any(|e| e.name == "sub" && e.is_dir));
        conn.remove(sub.to_str().unwrap(), true).await.expect("rmdir");
    });

    // Tunnel: echo server as the remote target, then connect through the forward.
    let echo_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let echo_port = echo_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = echo_listener.accept() {
            let mut buf = [0u8; 64];
            if let Ok(n) = stream.read(&mut buf) {
                let _ = stream.write_all(&buf[..n]);
            }
        }
    });
    let tunnel_local_port = free_port();
    let tunnel = TunnelDef {
        id: "t1".into(),
        name: "echo".into(),
        profile_id: "p1".into(),
        local_port: tunnel_local_port,
        remote_host: "127.0.0.1".into(),
        remote_port: echo_port,
    };
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let (status_tx, status_rx) = std::sync::mpsc::channel::<String>();
    let sp_clone = sp.clone();
    let profile_clone = profile.clone();
    let tunnel_handle = std::thread::spawn(move || {
        block_on(async move {
            let tx = status_tx;
            run_tunnel(&sp_clone, &profile_clone, &tunnel, None, stop_rx, move |line| {
                let _ = tx.send(line);
            })
            .await
        })
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut listening = false;
    while Instant::now() < deadline {
        match status_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) if line.starts_with("listening") => {
                listening = true;
                break;
            }
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    assert!(listening, "tunnel did not report listening");
    let mut client = TcpStream::connect(("127.0.0.1", tunnel_local_port)).expect("connect tunnel");
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    client.write_all(b"ping").unwrap();
    let mut buf = [0u8; 4];
    client.read_exact(&mut buf).expect("read echoed bytes");
    assert_eq!(&buf, b"ping");
    drop(client);
    let _ = stop_tx.send(true);
    let result = tunnel_handle.join().expect("tunnel thread");
    assert!(result.is_ok(), "tunnel error: {result:?}");

    let _ = fs::remove_dir_all(&root);
}
