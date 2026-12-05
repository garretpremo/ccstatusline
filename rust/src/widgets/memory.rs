//! The `free-memory` widget: used and total system memory.

use super::{labeled, Context};
use crate::jsnum::to_fixed;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};

const KB: f64 = 1024.0;
const MB: f64 = 1024.0 * 1024.0;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Formats a byte count the way the widget shows it: one decimal for
/// gigabytes, none below, stepping up a unit once the smaller one would round
/// to 1024.
///
/// ```text
/// 48_747_126_784 -> "45.4G"      536_346_624 -> "512M"      2048 -> "2K"
/// ```
fn format_bytes(bytes: f64) -> String {
    let rollover = 1024.0 - 0.5;
    if bytes >= MB * rollover {
        format!("{}G", to_fixed(bytes / GB, 1))
    } else if bytes >= KB * rollover {
        format!("{}M", to_fixed(bytes / MB, 0))
    } else if bytes >= KB {
        format!("{}K", to_fixed(bytes / KB, 0))
    } else {
        format!("{bytes}B")
    }
}

/// A `/proc/meminfo` value in bytes.
fn meminfo_bytes(meminfo: &str, field: &str) -> Option<f64> {
    let line = meminfo.lines().find(|line| line.starts_with(field))?;
    let kilobytes: f64 = line[field.len()..].split_whitespace().next()?.parse().ok()?;
    Some(kilobytes * 1024.0)
}

/// Renders the widget from `/proc/meminfo`, which is where Node's
/// `os.totalmem()` and `os.freemem()` read on Linux.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let path = context.env.var("CCSTATUSLINE_RS_MEMINFO").unwrap_or("/proc/meminfo");
    let Ok(meminfo) = std::fs::read_to_string(path) else {
        return unsupported("meminfo is unreadable");
    };
    let (Some(total), Some(available)) = (meminfo_bytes(&meminfo, "MemTotal:"), meminfo_bytes(&meminfo, "MemAvailable:")) else {
        return unsupported("meminfo lacks MemTotal or MemAvailable");
    };
    let value = format!("{}/{}", format_bytes(total - available), format_bytes(total));
    Ok(Some(labeled(item, "Mem: ", &value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with};

    #[test]
    fn byte_counts_step_through_units() {
        assert_eq!(format_bytes(48_747_126_784.0), "45.4G");
        assert_eq!(format_bytes(536_870_912.0), "512M");
        assert_eq!(format_bytes(1023.6 * MB), "1.0G");
        assert_eq!(format_bytes(1023.4 * MB), "1023M");
        assert_eq!(format_bytes(1023.6 * KB), "1M");
        assert_eq!(format_bytes(2048.0), "2K");
        assert_eq!(format_bytes(512.0), "512B");
    }

    #[test]
    fn renders_from_a_meminfo_file() {
        let path = std::env::temp_dir().join(format!("ccsl-rs-meminfo-{}", std::process::id()));
        std::fs::write(&path, "MemTotal:       64000000 kB\nMemFree:         1000000 kB\nMemAvailable:   16000000 kB\n").unwrap();
        let mut env = env();
        env.vars.insert("CCSTATUSLINE_RS_MEMINFO".into(), path.to_str().unwrap().into());
        let rendered = render_with(r#"{"id":"1","type":"free-memory"}"#, "{}", &env).unwrap();
        assert_eq!(rendered.as_deref(), Some("Mem: 45.8G/61.0G"));
        std::fs::write(&path, "MemTotal: 64000000 kB\n").unwrap();
        assert!(render_with(r#"{"id":"1","type":"free-memory"}"#, "{}", &env).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(render_with(r#"{"id":"1","type":"free-memory"}"#, "{}", &env).is_err());
    }
}
