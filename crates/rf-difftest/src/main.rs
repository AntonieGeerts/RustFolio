//! `rf-difftest` binary — see `rf_difftest::run::USAGE` and the crate README.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(rf_difftest::run::main_with_args(args));
}
