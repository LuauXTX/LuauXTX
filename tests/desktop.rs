use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

fn run(name: &str, input: &[u8]) -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    for entry in fs::read_dir("tests/desktop").unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            fs::copy(&path, temp.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_luauxtx"))
        .current_dir(temp.path())
        .args(if name == "ipc.luau" {
            vec!["--allow-ipc", name]
        } else {
            vec![name]
        })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed().as_secs() > 60 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{name} timed out")
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{name}: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
#[test]
fn files_modules() {
    run("files.luau", b"");
}
#[test]
fn cli() {
    assert_eq!(
        run("cli.luau", "☃\r\nsecret\nx\0y".as_bytes()),
        "☃!".as_bytes()
    );
}
#[test]
fn streams() {
    run("streams.luau", b"");
}
#[test]
fn ipc() {
    run("ipc.luau", b"");
}
#[test]
fn parallel() {
    run("parallel.luau", b"");
}
#[test]
fn system() {
    run("system.luau", b"");
}
#[test]
fn compression() {
    run("compression.luau", b"");
}
#[test]
fn database() {
    run("database.luau", b"");
}

#[test]
fn http() {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for i in 0..3 {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut req = vec![];
            let mut buf = [0; 8192];
            while !req.ends_with(if i == 0 {
                b"0\r\n\r\n" as &[u8]
            } else {
                b"\r\n\r\n"
            }) {
                let n = conn.read(&mut buf).unwrap();
                assert!(n > 0);
                req.extend_from_slice(&buf[..n]);
            }
            if i == 0 {
                assert!(req.windows(5).any(|v| v == b"x\0abc"))
            }
            if i == 2 {
                std::thread::sleep(std::time::Duration::from_millis(300));
                break;
            }
            conn.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nA\0BC\r\n3\r\nDEF\r\n0\r\n\r\n").unwrap();
        }
    });
    let out = Command::new(env!("CARGO_BIN_EXE_luauxtx"))
        .arg("tests/desktop/http.luau")
        .arg(format!("http://{addr}/"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().unwrap();
}
