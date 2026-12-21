//! msconvert-compatible command line (owner: S0-cli unit): argv and configuration-file parsing
//! with boost::program_options semantics, verbatim help text, output naming, exit codes, and the
//! driver loop around a pluggable conversion [`Engine`].
//!
//! Entry points: [`parse_args`] (msconvert's `parseCommandLine`), [`run()`] (`go`),
//! [`output_filename`] (`Config::outputFilename`).

pub mod config;
pub mod help;
pub mod integer_set;
pub mod options;
pub mod output;
pub mod parse;
pub mod pathmask;
pub mod po;
pub mod run;

pub use config::{Config, Format, WriteConfig};
pub use integer_set::IntegerSet;
pub use output::{output_filename, output_is_input};
pub use parse::{CliOutcome, OutcomeKind, command_line_parameters, parse_args, parse_args_in};
pub use run::{
    CONSOLE_EOL, Console, ConvertError, Engine, UnwiredEngine, emit_outcome, run, run_with_console,
    use_worker_threads, use_worker_threads_for_merge,
};
