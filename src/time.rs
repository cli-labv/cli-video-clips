#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentRange {
    pub start: f64,
    pub end: f64,
}

impl SegmentRange {
    pub fn new(start: f64, end: f64) -> Result<Self, String> {
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
            return Err(
                "el inicio debe ser menor que el fin y ambos tiempos no negativos".to_owned(),
            );
        }
        Ok(Self { start, end })
    }

    pub fn validate_duration(self, duration: f64) -> Result<Self, String> {
        if !duration.is_finite() || duration <= 0.0 || self.end > duration {
            return Err(format!(
                "el rango termina en {:.3}s y supera la duración de {:.3}s",
                self.end, duration
            ));
        }
        Ok(self)
    }

    pub fn duration(self) -> f64 {
        self.end - self.start
    }
}

pub fn parse_timestamp(value: &str) -> Result<f64, String> {
    let value = value.trim();
    let parts: Vec<_> = value.split(':').collect();
    if !(1..=3).contains(&parts.len()) || parts.iter().any(|part| part.is_empty()) {
        return Err(format!("marca de tiempo no válida: {value}"));
    }

    let seconds = match parts.as_slice() {
        [seconds] => parse_seconds(seconds)?,
        [minutes, seconds] => {
            let minutes = parse_integer(minutes)?;
            let seconds = parse_seconds(seconds)?;
            if seconds >= 60.0 {
                return Err("los segundos de MM:SS deben ser menores que 60".to_owned());
            }
            minutes as f64 * 60.0 + seconds
        }
        [hours, minutes, seconds] => {
            let hours = parse_integer(hours)?;
            let minutes = parse_integer(minutes)?;
            let seconds = parse_seconds(seconds)?;
            if minutes >= 60 || seconds >= 60.0 {
                return Err(
                    "los minutos y segundos de HH:MM:SS deben ser menores que 60".to_owned(),
                );
            }
            hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds
        }
        _ => return Err(format!("marca de tiempo no válida: {value}")),
    };

    if seconds.is_finite() {
        Ok(seconds)
    } else {
        Err(format!("marca de tiempo fuera de rango: {value}"))
    }
}

pub fn parse_range_spec(value: &str) -> Result<SegmentRange, String> {
    let Some((start, end)) = value.split_once("..") else {
        return Err(format!("rango no válido: {value}; usa INICIO..FIN"));
    };
    if end.contains("..") {
        return Err(format!("rango no válido: {value}; usa INICIO..FIN"));
    }
    SegmentRange::new(parse_timestamp(start)?, parse_timestamp(end)?)
}

pub fn format_ffmpeg_time(seconds: f64) -> String {
    format!("{seconds:.6}")
}

pub fn time_token(seconds: f64) -> String {
    let total_millis = (seconds * 1000.0).round().max(0.0) as u64;
    let hours = total_millis / 3_600_000;
    let minutes = total_millis / 60_000 % 60;
    let whole_seconds = total_millis / 1000 % 60;
    let millis = total_millis % 1000;
    format!("{hours:02}-{minutes:02}-{whole_seconds:02}.{millis:03}")
}

fn parse_integer(value: &str) -> Result<u64, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("componente de tiempo no válido: {value}"));
    }
    value
        .parse::<u64>()
        .map_err(|_| format!("componente de tiempo fuera de rango: {value}"))
}

fn parse_seconds(value: &str) -> Result<f64, String> {
    if value.starts_with('-') || value.starts_with('+') {
        return Err(format!("los tiempos deben ser no negativos: {value}"));
    }
    let valid_number = value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && value.bytes().filter(|byte| *byte == b'.').count() <= 1
        && value.bytes().any(|byte| byte.is_ascii_digit());
    if !valid_number {
        return Err(format!("segundos no válidos: {value}"));
    }
    let seconds = value
        .parse::<f64>()
        .map_err(|_| format!("segundos no válidos: {value}"))?;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(format!("segundos fuera de rango: {value}"));
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::{SegmentRange, parse_range_spec, parse_timestamp};

    #[test]
    fn parses_supported_timestamp_shapes_and_decimals() {
        assert_eq!(parse_timestamp("90.25").unwrap(), 90.25);
        assert_eq!(parse_timestamp("01:30.5").unwrap(), 90.5);
        assert_eq!(parse_timestamp("01:02:03.25").unwrap(), 3723.25);
    }

    #[test]
    fn rejects_invalid_and_out_of_range_components() {
        for value in [
            "", "-1", "NaN", "1:60", "1:60:00", "1:02:60", "1::2", "1:2:3:4",
        ] {
            assert!(parse_timestamp(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn validates_range_order_and_media_duration() {
        assert!(SegmentRange::new(4.0, 4.0).is_err());
        assert!(SegmentRange::new(4.0, 3.0).is_err());
        assert!(
            SegmentRange::new(0.0, 5.0)
                .unwrap()
                .validate_duration(4.0)
                .is_err()
        );
        assert_eq!(parse_range_spec("0.5..1:30").unwrap().duration(), 89.5);
        assert!(parse_range_spec("2..1").is_err());
    }
}
