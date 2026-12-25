// SPDX-License-Identifier: MIT
fn main() -> std::process::ExitCode {
    niudrop_xiaomi::run_from_args(std::env::args().skip(1).collect())
}