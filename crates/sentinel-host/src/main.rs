//! `sentinel-host` binary (SPEC-0026 §4.2). All logic lives in the library.

fn main() {
    let code = sentinel_host::cli::run(std::env::args_os().skip(1).collect());
    std::process::exit(code);
}
