use std::{env, fs, path::PathBuf};
pub struct Config {
    pub width: usize,
    pub font: u8,
    pub mode: String,
    pub theme: String,
    pub intensity: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 76,
            font: 16,
            mode: "zen".into(),
            theme: "dark".into(),
            intensity: 60,
        }
    }
}
impl Config {
    pub fn load() -> Result<Self, String> {
        let path = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
            })
            .join("reader/config.toml");
        match fs::read_to_string(path) {
            Ok(s) => Self::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn parse(text: &str) -> Result<Self, String> {
        let mut cfg = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let err = format!("Invalid reader/config.toml setting on line {}", n + 1);
            let (k, v) = line.split_once('=').ok_or(&err)?;
            let v = v.trim().trim_matches(['"', '\'']);
            match k.trim() {
                "column_width" => {
                    cfg.width = v
                        .parse()
                        .ok()
                        .filter(|x| (20..=300).contains(x))
                        .ok_or(err)?
                }
                "font_size" => {
                    cfg.font = v.parse().ok().filter(|x| (6..=72).contains(x)).ok_or(err)?
                }
                "focus_intensity" => {
                    cfg.intensity = v.parse().ok().filter(|x| *x <= 100).ok_or(err)?
                }
                "theme" if matches!(v, "light" | "dark" | "mono") => cfg.theme = v.into(),
                "default_mode" if matches!(v, "zen" | "raw" | "focus") => cfg.mode = v.into(),
                _ => return Err(err),
            }
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_ranges() {
        let cfg = Config::parse(include_str!("../integration/config.toml")).unwrap();
        assert_eq!((cfg.width, cfg.font, cfg.intensity), (76, 16, 60));
        assert!(Config::parse("focus_intensity = 101").is_err());
        assert!(Config::parse("theme = 'light'\ndefault_mode = 'raw'").is_ok());
    }
}
