#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    chad::win::setup::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("chad is for Windows");
}
