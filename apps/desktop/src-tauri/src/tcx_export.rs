use crate::activity_export::{EncodedActivity, ExportInput, timer_spans, timestamp_utc};
use std::fmt::Write;
use training_core::activity::{MetricValue, Quality};

pub(crate) fn encode(input: &ExportInput) -> Result<EncodedActivity, &'static str> {
    let spans = timer_spans(input)?;
    let start = timestamp_utc(input.start_utc_ms, 0)?;
    let mut tracks = String::new();
    let mut distance = None;
    let mut estimated = false;
    let mut omitted = false;
    let mut samples = input.samples.iter().peekable();
    for span in spans {
        let mut track_open = false;
        while let Some(sample) = samples.next_if(|sample| sample.start_ms < span.end) {
            if sample.start_ms < span.start || sample.end_ms > span.end {
                continue;
            }
            if !track_open {
                tracks.push_str("<Track>");
                track_open = true;
            }
            let timestamp = timestamp_utc(input.start_utc_ms, sample.start_ms)?;
            write!(tracks, "<Trackpoint><Time>{timestamp}</Time>").unwrap();
            if let Some(value) = &sample.distance {
                distance = Some(value.value);
                write!(tracks, "<DistanceMeters>{}</DistanceMeters>", value.value).unwrap();
            }
            let mut integer = |metric: Option<&MetricValue>, min: u16, max: u16| {
                metric.and_then(|metric| {
                    let value = metric.value.round();
                    if metric.value < 0.0 || !(f64::from(min)..=f64::from(max)).contains(&value) {
                        omitted = true;
                        None
                    } else {
                        Some(value as u16)
                    }
                })
            };
            if let Some(value) = integer(sample.heart_rate.as_ref(), 1, 255) {
                write!(
                    tracks,
                    "<HeartRateBpm><Value>{value}</Value></HeartRateBpm>"
                )
                .unwrap();
            }
            if let Some(value) = integer(sample.cadence.as_ref(), 0, 254) {
                write!(tracks, "<Cadence>{value}</Cadence>").unwrap();
            }
            let watts = integer(sample.power.as_ref(), 0, u16::MAX);
            if sample.speed.is_some() || watts.is_some() {
                tracks.push_str("<Extensions><ns3:TPX>");
                if let Some(value) = &sample.speed {
                    write!(tracks, "<ns3:Speed>{}</ns3:Speed>", value.value).unwrap();
                }
                if let Some(value) = watts {
                    write!(tracks, "<ns3:Watts>{value}</ns3:Watts>").unwrap();
                }
                tracks.push_str("</ns3:TPX></Extensions>");
            }
            estimated |= [&sample.speed, &sample.distance]
                .into_iter()
                .flatten()
                .any(|value| value.quality == Quality::Estimated);
            tracks.push_str("</Trackpoint>");
        }
        if track_open {
            tracks.push_str("</Track>");
        }
    }

    let total_seconds = input.active_ms as f64 / 1000.0;
    // The TCX schema requires lap distance and calories. A ride without a
    // recorded distance or calorie value writes zero rather than NaN.
    let distance = distance.map_or_else(|| "0".into(), |value| value.to_string());
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<TrainingCenterDatabase xmlns="http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2" xmlns:ns3="http://www.garmin.com/xmlschemas/ActivityExtension/v2">
<Activities><Activity Sport="Biking"><Id>{start}</Id><Lap StartTime="{start}">
<TotalTimeSeconds>{total_seconds}</TotalTimeSeconds><DistanceMeters>{distance}</DistanceMeters>
<Calories>0</Calories><Intensity>Active</Intensity><TriggerMethod>Manual</TriggerMethod>
{tracks}</Lap></Activity></Activities></TrainingCenterDatabase>
"#
    );
    let mut warnings = vec!["TCX rounds heart rate, cadence and power to whole units. Calories are unavailable and the required lap field is zero.".into()];
    if estimated {
        warnings.push("Indoor speed and distance can include estimates.".into());
    }
    if omitted {
        warnings.push("Some values could not be represented in TCX and were omitted, including negative power if present.".into());
    }
    if input.interrupted {
        warnings.push("This interrupted activity exports only its confirmed saved portion.".into());
    }
    Ok(EncodedActivity {
        bytes: xml.into_bytes(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use quick_xml::{Reader, events::Event};
    use std::collections::BTreeMap;

    #[test]
    fn parses_indoor_ride_with_pause_and_optional_measurements() {
        let mut input = crate::fit_export::tests::input();
        let reading = |value| MetricValue {
            value,
            coverage_ms: 750,
            source_id: "power".into(),
            quality: Quality::Estimated,
        };
        input.samples[1].cadence = Some(reading(84.6));
        input.samples[1].speed = Some(reading(5.25));
        let mut paused_sample = input.samples[0].clone();
        paused_sample.start_ms = 1_000;
        paused_sample.end_ms = 1_250;
        paused_sample.sequence = 3;
        input.samples[2].sequence = 4;
        input.samples.insert(2, paused_sample);
        let encoded = encode(&input).unwrap();
        let mut reader = Reader::from_reader(encoded.bytes.as_slice());
        reader.config_mut().trim_text(true);
        let mut fields = BTreeMap::new();
        let mut path = Vec::new();
        let mut trackpoints = Vec::new();
        let mut tracks = Vec::new();
        loop {
            match reader.read_event().unwrap() {
                Event::Start(tag) => {
                    let name = tag.name().into_inner();
                    if name == "TrainingCenterDatabase" {
                        assert_eq!(
                            tag.try_get_attribute("xmlns")
                                .unwrap()
                                .unwrap()
                                .value
                                .as_ref(),
                            "http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2"
                        );
                        assert_eq!(
                            tag.try_get_attribute("xmlns:ns3")
                                .unwrap()
                                .unwrap()
                                .value
                                .as_ref(),
                            "http://www.garmin.com/xmlschemas/ActivityExtension/v2"
                        );
                    }
                    if name == "Activity" {
                        assert_eq!(
                            tag.try_get_attribute("Sport")
                                .unwrap()
                                .unwrap()
                                .value
                                .as_ref(),
                            "Biking"
                        );
                    }
                    path.push(name.to_owned());
                }
                Event::Text(text) => {
                    fields.insert(path.join("/"), text.into_inner().into_owned());
                }
                Event::End(tag) => {
                    assert_eq!(path.pop().unwrap(), tag.name().as_ref());
                    let prefix = "TrainingCenterDatabase/Activities/Activity/Lap/Track/Trackpoint/";
                    if tag.name().as_ref() == "Trackpoint" {
                        trackpoints.push(
                            fields
                                .extract_if(.., |key, _| key.starts_with(prefix))
                                .map(|(key, value)| (key[prefix.len()..].to_owned(), value))
                                .collect::<BTreeMap<_, _>>(),
                        );
                    }
                    if tag.name().as_ref() == "Track" {
                        tracks.push(std::mem::take(&mut trackpoints));
                    }
                }
                Event::Eof => break,
                event => assert!(matches!(event, Event::Decl(_))),
            }
        }
        assert!(path.is_empty());
        assert_eq!(
            fields["TrainingCenterDatabase/Activities/Activity/Lap/TotalTimeSeconds"],
            "1.5"
        );
        let [first, second] = tracks.as_slice() else {
            panic!("expected two active tracks");
        };
        let [zero, measured] = first.as_slice() else {
            panic!("expected two samples in the first track");
        };
        let [last] = second.as_slice() else {
            panic!("expected one sample after resuming");
        };
        let watts = "Extensions/ns3:TPX/ns3:Watts";
        assert_eq!(zero["Time"], "2023-11-14T22:13:20.000Z");
        assert_eq!(zero[watts], "0");
        assert_eq!(zero.len(), 2);
        assert_eq!(measured["Time"], "2023-11-14T22:13:20.250Z");
        assert_eq!(measured["HeartRateBpm/Value"], "120");
        assert_eq!(measured["Cadence"], "85");
        assert_eq!(measured["Extensions/ns3:TPX/ns3:Speed"], "5.25");
        assert_eq!(measured[watts], "200");
        assert_eq!(measured.len(), 5);
        assert_eq!(last["Time"], "2023-11-14T22:13:22.000Z");
        assert_eq!(last["DistanceMeters"], "0");
        assert_eq!(last.len(), 2);
    }
}
