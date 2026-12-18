//! Effect settings as words: what people type, and what is saved between runs.

use mic_dsp::{Gate, Preset, Settings, Steady};

use crate::Result;

pub const NAMES: [&str; 10] = [
    "echo",
    "steady",
    "noise",
    "gate",
    "gain",
    "auto",
    "eq",
    "high-pass",
    "ceiling",
    "bypass",
];

pub fn preset(name: &str) -> Result<Settings> {
    Preset::from_name(name)
        .map(Preset::settings)
        .ok_or_else(|| "sound takes calls, gaming, recording or raw".into())
}

/// The settings as the same words a person would type, one per line.
pub fn to_words(e: &Settings) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    let steady = match e.steady {
        Steady::Off => "off",
        Steady::Low => "low",
        Steady::Moderate => "medium",
        Steady::High => "high",
        Steady::VeryHigh => "max",
    };
    let eq: Vec<String> = e.eq_db.iter().map(|b| b.to_string()).collect();
    [
        format!("echo {}", on(e.echo)),
        format!("steady {steady}"),
        format!("noise {}", e.noise * 100.0),
        format!(
            "gate {}",
            e.gate.map_or("off".into(), |g| g.threshold_db.to_string())
        ),
        format!("gain {}", e.gain_db),
        format!("auto {}", on(e.auto_level)),
        format!("eq {}", eq.join(",")),
        format!(
            "high-pass {}",
            e.high_pass_hz.map_or("off".into(), |f| f.to_string())
        ),
        format!("ceiling {}", e.ceiling_db),
        format!("bypass {}", on(e.bypass)),
    ]
    .iter()
    .map(|l| l.clone() + "\n")
    .collect()
}

/// Reads saved words back. Lines that no longer make sense are skipped, so an
/// old or hand-edited file never stops the microphone from starting.
pub fn from_words(text: &str) -> Settings {
    let mut e = Settings::default();
    for line in text.lines() {
        if let Some((name, value)) = line.trim().split_once(' ') {
            let mut next = e;
            if set(&mut next, name, value.trim()).is_ok() {
                e = next;
            }
        }
    }
    e
}

/// Changes one effect setting from words like `gate -45`.
pub fn set(e: &mut Settings, name: &str, value: &str) -> Result<()> {
    let number = |v: &str| -> Result<f32> {
        v.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("'{v}' is not a number").into())
    };
    let switch = |v: &str| -> Result<bool> {
        match v {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("{name} takes on or off").into()),
        }
    };
    match name {
        "echo" => e.echo = switch(value)?,
        "steady" => {
            e.steady = match value {
                "off" => Steady::Off,
                "low" => Steady::Low,
                "medium" => Steady::Moderate,
                "high" => Steady::High,
                "max" => Steady::VeryHigh,
                _ => return Err("steady takes off, low, medium, high or max".into()),
            }
        }
        "noise" => e.noise = number(value)? / 100.0,
        "gate" if value == "off" => e.gate = None,
        "gate" => {
            e.gate = Some(Gate {
                threshold_db: number(value)?,
                ..e.gate.unwrap_or(Gate {
                    threshold_db: -45.0,
                    release_ms: 200.0,
                    range_db: 30.0,
                })
            });
        }
        "gain" => e.gain_db = number(value)?,
        "auto" => e.auto_level = switch(value)?,
        "eq" => {
            let bands: Vec<f32> = value.split(',').map(number).collect::<Result<_>>()?;
            e.eq_db = bands
                .try_into()
                .map_err(|_| "eq takes five numbers, like 0,2,0,3,1")?;
        }
        "high-pass" if value == "off" => e.high_pass_hz = None,
        "high-pass" => e.high_pass_hz = Some(number(value)?),
        "ceiling" => e.ceiling_db = number(value)?,
        "bypass" => e.bypass = switch(value)?,
        _ => return Err(format!("unknown effect '{name}'").into()),
    }
    *e = e.clamped();
    Ok(())
}

pub fn describe(e: &Settings) -> String {
    if e.bypass {
        return format!("effects bypassed, ceiling {} dB", e.ceiling_db);
    }
    let gate = e
        .gate
        .map_or("off".into(), |g| format!("{} dB", g.threshold_db));
    let high = e.high_pass_hz.map_or("off".into(), |f| format!("{f} Hz"));
    let steady = match e.steady {
        Steady::Off => "off",
        Steady::Low => "low",
        Steady::Moderate => "medium",
        Steady::High => "high",
        Steady::VeryHigh => "max",
    };
    format!(
        "echo {}, steady {steady}, noise {:.0}%, gate {gate}, gain {} dB, auto {}, eq {:?}, high-pass {high}, ceiling {} dB",
        if e.echo { "on" } else { "off" },
        e.noise * 100.0,
        e.gain_db,
        if e.auto_level { "on" } else { "off" },
        e.eq_db,
        e.ceiling_db
    )
}
