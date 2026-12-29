//! Record raw arguments with NUL boundaries, including empty arguments.
use std::env;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn main() -> io::Result<ExitCode> {
    let mut out = File::create(env::var_os("ARGV_LOG").unwrap())?;
    writeln!(out, "{}", env!("HB_RELEASE_ORIGIN"))?;
    writeln!(out, "{}", env!("HB_RELEASE_PUBKEY"))?;
    for arg in env::args_os().skip(1) {
        out.write_all(arg.as_bytes())?;
        out.write_all(&[0])?;
    }
    Ok(ExitCode::from(if env::var_os("FAIL_INSTALL").is_some() {
        37
    } else {
        0
    }))
}
