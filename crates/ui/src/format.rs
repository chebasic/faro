//! Texts for numbers, in Spanish.

use faro_api::{Phase, Progress, Region};

/// Decimal units, as disks and Steam report them, with a decimal comma.
pub fn bytes(n: u64) -> String {
    let (value, unit) = match n {
        1_000_000_000.. => (n as f64 / 1e9, "GB"),
        1_000_000.. => (n as f64 / 1e6, "MB"),
        _ => (n as f64 / 1e3, "KB"),
    };
    format!("{value:.1} {unit}").replace('.', ",")
}

pub fn remaining(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("quedan {} s", seconds.max(1)),
        60..=3599 => format!("quedan {} min", seconds.div_ceil(60)),
        _ => format!("quedan {} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

pub fn phase(p: Phase) -> &'static str {
    match p {
        Phase::Preparing => "Preparando",
        Phase::Downloading => "Descargando",
        Phase::Verifying => "Verificando",
        Phase::Finishing => "Terminando",
    }
}

/// `None` while the total is not known.
pub fn fraction(p: &Progress) -> Option<f32> {
    (p.total > 0).then(|| (p.done as f64 / p.total as f64).clamp(0.0, 1.0) as f32)
}

/// "42 % · 21,3 GB de 50,6 GB · 45,0 MB/s · quedan 11 min", with what is known.
pub fn progress(p: &Progress) -> String {
    let mut parts = Vec::new();
    if let Some(f) = fraction(p) {
        // Rounded down, so 100 % only shows when it is done.
        parts.push(format!("{} %", (f * 100.0) as u32));
        parts.push(format!("{} de {}", bytes(p.done), bytes(p.total)));
    }
    if p.bytes_per_second > 0 {
        parts.push(format!("{}/s", bytes(p.bytes_per_second)));
        if p.total > p.done {
            parts.push(remaining((p.total - p.done) / p.bytes_per_second));
        }
    }
    parts.join(" · ")
}

pub fn region(r: Region) -> &'static str {
    match r {
        Region::Eu => "Europa",
        Region::Us => "América",
        Region::Kr => "Corea",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_a_decimal_comma() {
        assert_eq!(bytes(50_600_000_000), "50,6 GB");
        assert_eq!(bytes(45_200_000), "45,2 MB");
    }

    #[test]
    fn time_left() {
        assert_eq!(remaining(0), "quedan 1 s");
        assert_eq!(remaining(61), "quedan 2 min");
        assert_eq!(remaining(4320), "quedan 1 h 12 min");
    }

    #[test]
    fn progress_shows_only_what_is_known() {
        let mut p = Progress {
            phase: Phase::Preparing,
            done: 0,
            total: 0,
            bytes_per_second: 0,
        };
        assert_eq!(progress(&p), "");
        p = Progress {
            done: 999,
            total: 1000,
            ..p
        };
        assert!(progress(&p).starts_with("99 %"));
    }
}
