//! `msc-cli-contract`: the CLI with a stub engine, used only by the oracle contract tests. The real `msconvert` binary is crates/app.

use rawbridge_cli::cli::{Console, UnwiredEngine, emit_outcome, parse_args, run};

fn main() {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let code = match parse_args(&argv) {
        Err(outcome) => {
            emit_outcome(&outcome, &mut Console::stdio(false));
            outcome.exit_code
        }
        Ok(config) => {
            if !config.parse_notices.is_empty() {
                Console::stdio(false).stdout(&config.parse_notices);
            }
            run(&config, &UnwiredEngine)
        }
    };
    std::process::exit(code);
}
