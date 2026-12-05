use crate::activity_export::{EncodedActivity, ExportInput, timestamp_utc};
use std::fmt::Write;
use training_core::activity::Quality;

const HEADER: &str = "schema_version,elapsed_s,duration_s,timestamp_utc,power_w,heart_rate_bpm,cadence_rpm,speed_mps,trainer_speed_mps,distance_m,power_quality,heart_rate_quality,cadence_quality,speed_quality,trainer_speed_quality,distance_quality\r\n";

pub(crate) fn encode(input: &ExportInput) -> Result<EncodedActivity, &'static str> {
    let mut csv = String::from(HEADER);
    for sample in &input.samples {
        let start = sample.start_ms;
        let duration = sample.end_ms - start;
        let timestamp = timestamp_utc(input.start_utc_ms, start)?;
        write!(
            csv,
            "1,{}.{:03},{}.{:03},",
            start / 1000,
            start % 1000,
            duration / 1000,
            duration % 1000,
        )
        .unwrap();
        write_text_cell(&mut csv, &timestamp);

        let [power, heart_rate, cadence, speed] = sample.metrics();
        let metrics = [
            power,
            heart_rate,
            cadence,
            speed,
            sample.trainer_speed.as_ref(),
            sample.distance.as_ref(),
        ];
        for metric in metrics {
            csv.push(',');
            if let Some(metric) = metric {
                let value = if metric.value == 0.0 {
                    0.0
                } else {
                    metric.value
                };
                write!(csv, "{value}").unwrap();
            }
        }
        for metric in metrics {
            csv.push(',');
            if let Some(metric) = metric {
                let quality = match metric.quality {
                    Quality::Measured => "measured",
                    Quality::Estimated => "estimated",
                };
                write_text_cell(&mut csv, quality);
            }
        }
        csv.push_str("\r\n");
    }
    let warnings = if input.interrupted {
        vec!["This interrupted activity exports only its confirmed saved portion.".into()]
    } else {
        Vec::new()
    };
    Ok(EncodedActivity {
        bytes: csv.into_bytes(),
        warnings,
    })
}

fn write_text_cell(csv: &mut String, text: &str) {
    let quoted = text.contains([',', '"', '\r', '\n', '\t']);
    if quoted {
        csv.push('"');
    }
    if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        csv.push('\'');
    }
    for ch in text.chars() {
        if ch == '"' {
            csv.push('"');
        }
        csv.push(ch);
    }
    if quoted {
        csv.push('"');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use training_core::activity::MetricValue;

    #[test]
    fn parses_canonical_rows_with_exact_timestamps_units_and_optional_values() {
        let mut input = crate::fit_export::tests::input();
        let reading = |value, quality| {
            Some(MetricValue {
                value,
                coverage_ms: 750,
                source_id: "power".into(),
                quality,
            })
        };
        input.samples[0].power.as_mut().unwrap().value = -0.0;
        input.samples[1].cadence = reading(84.6, Quality::Measured);
        input.samples[1].speed = reading(5.25, Quality::Estimated);
        input.samples[1].trainer_speed = reading(4.5, Quality::Measured);
        input.samples[2].distance.as_mut().unwrap().value = 12.75;

        let encoded = encode(&input).unwrap();
        let csv = std::str::from_utf8(&encoded.bytes).unwrap();
        assert!(csv.ends_with("\r\n"));
        let mut lines = csv.split_terminator("\r\n");
        assert_eq!(
            lines.next().unwrap(),
            "schema_version,elapsed_s,duration_s,timestamp_utc,power_w,heart_rate_bpm,cadence_rpm,speed_mps,trainer_speed_mps,distance_m,power_quality,heart_rate_quality,cadence_quality,speed_quality,trainer_speed_quality,distance_quality"
        );
        let rows: Vec<_> = lines
            .map(|line| line.split(',').collect::<Vec<_>>())
            .collect();
        assert_eq!(rows.len(), 3);
        for (row, (elapsed, duration, timestamp)) in rows.iter().zip([
            (0.0, 0.25, "2023-11-14T22:13:20.000Z"),
            (0.25, 0.75, "2023-11-14T22:13:20.250Z"),
            (2.0, 0.5, "2023-11-14T22:13:22.000Z"),
        ]) {
            assert_eq!(row.len(), 16);
            assert_eq!(row[0], "1");
            assert_eq!(row[1].parse::<f64>().unwrap(), elapsed);
            assert_eq!(row[2].parse::<f64>().unwrap(), duration);
            assert_eq!(row[3], timestamp);
        }
        assert_eq!(
            &rows[0][4..],
            ["0", "", "", "", "", "", "measured", "", "", "", "", ""]
        );
        assert_eq!(
            &rows[1][4..],
            [
                "200",
                "120",
                "84.6",
                "5.25",
                "4.5",
                "",
                "measured",
                "measured",
                "measured",
                "estimated",
                "measured",
                "",
            ]
        );
        assert_eq!(
            &rows[2][4..],
            [
                "-10", "", "", "", "", "12.75", "measured", "", "", "", "", "measured",
            ]
        );
    }

    #[test]
    fn quotes_delimiters_and_neutralizes_text_formula_prefixes() {
        for (text, expected) in [
            ("=1+1", "'=1+1"),
            ("+42", "'+42"),
            ("-42", "'-42"),
            ("@name", "'@name"),
            ("\tvalue", "\"'\tvalue\""),
            ("\rvalue", "\"'\rvalue\""),
            ("a,b\"c\r\nd", "\"a,b\"\"c\r\nd\""),
            ("=a,b", "\"'=a,b\""),
        ] {
            let mut cell = String::new();
            write_text_cell(&mut cell, text);
            assert_eq!(cell, expected);
        }
    }
}
