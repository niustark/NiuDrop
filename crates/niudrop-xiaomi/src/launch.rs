// SPDX-License-Identifier: MIT
//! 小米互传 worker 的命令行参数解析。

/// `XiaoMiShare.exe` 的启动配置。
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

impl LaunchOptions {
    /// 支持 `--flag value` 与 `--flag=value`；未知参数原样保存在 `extra_args`。
    pub fn parse(args: &[String]) -> Self {
        let mut parsed = Self::default();
        let mut cursor = 0usize;
        while cursor < args.len() {
            let token = &args[cursor];
            let (name, inline_value) = match token.split_once('=') {
                Some((head, tail)) if is_known_flag(head) => (head, Some(tail)),
                _ => (token.as_str(), None),
            };

            let take_value = |cursor: &mut usize| -> Option<String> {
                if let Some(value) = inline_value {
                    return Some(value.to_owned());
                }
                if *cursor + 1 >= args.len() {
                    return None;
                }
                *cursor += 1;
                Some(args[*cursor].clone())
            };

            match name {
                "--address" => {
                    if let Some(value) = take_value(&mut cursor) {
                        parsed.address = value;
                    }
                }
                "--prefix" => {
                    if let Some(value) = take_value(&mut cursor) {
                        if let Ok(number) = value.trim().parse::<i64>() {
                            if (0..=32).contains(&number) {
                                parsed.prefix = number as u8;
                            }
                        }
                    }
                }
                "--name" => {
                    if let Some(value) = take_value(&mut cursor) {
                        parsed.device_name = value;
                    }
                }
                "--folder" => {
                    if let Some(value) = take_value(&mut cursor) {
                        parsed.save_folder = value;
                    }
                }
                other => parsed.extra_args.push(other.to_owned()),
            }
            cursor += 1;
        }
        parsed
    }
}

fn is_known_flag(flag: &str) -> bool {
    matches!(flag, "--address" | "--prefix" | "--name" | "--folder")
}

#[cfg(test)]
mod tests {
    use super::LaunchOptions;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn mixed_forms_roundtrip() {
        let options = LaunchOptions::parse(&strings(&[
            "--address=10.0.0.5",
            "--prefix",
            "20",
            "--name",
            "书房电脑",
            "--folder=C:\\接收",
            "--lyra",
        ]));
        assert_eq!(options.address, "10.0.0.5");
        assert_eq!(options.prefix, 20);
        assert_eq!(options.device_name, "书房电脑");
        assert_eq!(options.save_folder, r"C:\接收");
        assert_eq!(options.extra_args, vec!["--lyra".to_string()]);
    }

    #[test]
    fn invalid_prefix_is_ignored() {
        let options = LaunchOptions::parse(&strings(&["--prefix", "99", "--prefix", "-3"]));
        assert_eq!(options.prefix, 24);
    }
}