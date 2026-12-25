// SPDX-License-Identifier: MIT
//! NiuDrop 小米互传引擎（Lyra / MiShare）。

mod ble;
mod launch;
mod worker;

pub use launch::LaunchOptions;
pub use worker::run;

pub fn run_from_args(args: Vec<String>) -> std::process::ExitCode {
    let opts = LaunchOptions::parse(&args);
    if opts.save_folder.trim().is_empty() {
        eprintln!("Error: missing save folder");
        return std::process::ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("Error: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(opts)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err:#}");
            std::process::ExitCode::FAILURE
        }
    }
}