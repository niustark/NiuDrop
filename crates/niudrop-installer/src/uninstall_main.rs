#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 独立的轻量卸载程序：只包含卸载逻辑，不嵌入安装载荷。

mod cli;
mod fsops;
mod ui;
mod uninstall_flow;
mod util;

use cli::has_flag;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = has_flag(&args, "--silent");
    if let Err(e) = uninstall_flow::run_uninstall(&args, silent) {
        if !silent {
            eprintln!("{e}");
        }
        std::process::exit(1);
    }
}