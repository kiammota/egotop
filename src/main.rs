use std::io::{self, Write};
use std::process;

fn main() {
    match egotop::cli::run() {
        Ok(0) => {}
        Ok(code) => process::exit(code),
        Err(err) => {
            let msg = format!("{err:#}");
            let line = if msg.starts_with("egotop: ") {
                format!("{msg}\n")
            } else {
                format!("egotop: {msg}\n")
            };
            let _ = io::stderr().write_all(line.as_bytes());
            process::exit(1);
        }
    }
}
