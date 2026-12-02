//! Run DeskNotes as a standard Laravel for Rust HTTP server (`http://127.0.0.1:8000`).

use std::process::ExitCode;

fn main() -> ExitCode {
    desknotes_demo::configure().run()
}
