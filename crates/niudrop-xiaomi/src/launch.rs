// SPDX-License-Identifier: AGPL-3.0-only
//! NiuDrop 启动参数解析。
//!
//! 主程序拉起 worker 时通过命令行传：`--address`（本机 IPv4）、`--prefix`
//! （网段前缀长度）、`--name`（本机显示名）、`--folder`（接收目录）。
//! 形如 `--flag value` 和 `--flag=value` 都接受，未识别的参数按原顺序收集到
//! `extra_args`（例如 `--lyra`、`--selftest`）。

/// worker 启动参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    pub address: String,
    pub prefix: u8,
    pub device_name: String,
    pub save_folder: String,
    pub extra_args: Vec<String>,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            address: String::new(),
            prefix: 24,
            device_name: String::new(),
            save_folder: String::new(),
            extra_args: Vec::new(),
        }
    }
}

const KNOWN: [&str; 4] = ["--address", "--prefix", "--name", "--folder"];

impl LaunchOptions {
    pub fn parse(args: &[String]) -> Self {
        let mut options = Self::default();
        let mut index = 0usize;
        while index < args.len() {
            let raw = args[index].as_str();
            let (flag, inline) = match raw.split_once('=') {
                Some((flag, value)) if KNOWN.contains(&flag) => (flag, Some(value)),
                _ => (raw, None),
            };
            match flag {
                "--address" => {
                    if let Some(value) = take_value(args, &mut index, inline) {
                        options.address = value;
                    }
                }
                "--prefix" => {
                    if let Some(value) = take_value(args, &mut index, inline) {
                        // 非法或超出 0..=32 的值保持默认 24，不让 worker 直接退出
                        if let Ok(prefix) = value.trim().parse::<i64>() {
                            if (0..=32).contains(&prefix) {
                                options.prefix = prefix as u8;
                            }
                        }
                    }
                }
                "--name" => {
                    if let Some(value) = take_value(args, &mut index, inline) {
                        options.device_name = value;
                    }
                }
                "--folder" => {
                    if let Some(value) = take_value(args, &mut index, inline) {
                        options.save_folder = value;
                    }
                }
                _ => options.extra_args.push(raw.to_string()),
            }
            index += 1;
        }
        options
    }
}

fn take_value(args: &[String], index: &mut usize, inline: Option<&str>) -> Option<String> {
    if let Some(value) = inline {
        return Some(value.to_string());
    }
    if *index + 1 < args.len() {
        *index += 1;
        Some(args[*index].clone())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::LaunchOptions;

    fn parse(args: &[&str]) -> LaunchOptions {
        LaunchOptions::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_separated_and_inline_flags() {
        let opts = parse(&[
            "--address",
            "192.168.1.10",
            "--prefix=16",
            "--name=牛投",
            "--folder=C:\\recv",
        ]);
        assert_eq!(opts.address, "192.168.1.10");
        assert_eq!(opts.prefix, 16);
        assert_eq!(opts.device_name, "牛投");
        assert_eq!(opts.save_folder, "C:\\recv");
        assert!(opts.extra_args.is_empty());
    }

    #[test]
    fn keeps_unknown_args_and_defaults() {
        let opts = parse(&["--lyra", "--prefix", "99"]);
        assert_eq!(opts.extra_args, vec!["--lyra".to_string()]);
        assert_eq!(opts.prefix, 24);
    }
}