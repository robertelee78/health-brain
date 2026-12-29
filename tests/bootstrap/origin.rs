//! Bind before launching the suite so no other process can win the port race.
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

fn serve(socket: TcpStream, root: &Path, log: &mut File) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut input = BufReader::new(&socket).take(16 * 1024).lines();
    let request = input.next().unwrap_or(Ok(String::new()))?;
    for header in input {
        if header?.is_empty() {
            break;
        }
    }
    let mut out = &socket;
    let path = request.split_whitespace().nth(1).unwrap_or("");
    writeln!(log, "{path}")?;
    let relative = Path::new(path.trim_start_matches('/'));
    let file = root.join(relative);
    if !request.starts_with("GET /")
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        || !file.is_file()
        || !file.canonicalize()?.starts_with(root)
    {
        return write!(out, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    }
    let file = File::open(file)?;
    let len = file.metadata()?.len();
    let truncate =
        fs::read_to_string(root.with_file_name("truncate")).is_ok_and(|p| p.trim() == path);
    write!(
        out,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {len}\r\n\r\n"
    )?;
    io::copy(
        &mut file.take(len.saturating_sub(u64::from(truncate))),
        &mut out,
    )?;
    Ok(())
}

fn main() -> io::Result<ExitCode> {
    let root = fs::canonicalize(env::var_os("origin_root").unwrap())?;
    let mut log = File::options()
        .append(true)
        .create(true)
        .open(env::var_os("request_log").unwrap())?;
    let server = TcpListener::bind("127.0.0.1:0")?;
    let address = server.local_addr()?;
    // The test CA authenticates the separate literal-URL endpoint. Never
    // broaden the sandbox to all localhost ports or to a public destination.
    let tls_port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    thread::spawn(move || {
        for socket in server.incoming() {
            if let Err(error) = socket.and_then(|socket| serve(socket, &root, &mut log)) {
                eprintln!("fixture request: {error}");
            }
        }
    });

    // Linux starts in a loopback-only network namespace. On macOS restrict
    // outbound Internet sockets for the suite and every child to these ports.
    let mut suite = if cfg!(target_os = "macos") {
        let mut sandbox = Command::new("sandbox-exec");
        sandbox.arg("-p").arg(format!(
            "(version 1)(allow default)(deny network-outbound (remote ip \"*:*\"))\
             (allow network-outbound (remote ip \"localhost:{}\") (remote ip \"localhost:{tls_port}\"))",
            address.port()
        ));
        sandbox.arg("/bin/sh");
        sandbox
    } else {
        Command::new("/bin/sh")
    };
    let status = suite
        .args(env::args_os().skip(1))
        .env("HB_RELEASE_ORIGIN", format!("http://{address}"))
        .env("tls_port", tls_port.to_string())
        .status()?;
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}
