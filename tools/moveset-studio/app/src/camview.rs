//! Reading a camera asset (a LevelSequence under /Game/Sequencer/, such as `Pl01_pu000_cam`): the camera's lens settings
//! and what each animated property does over time (focal length, aperture, focus distance, post-process floats), so a
//! Plus Ultra's camera can be looked at without the engine. Read only; editing camera keys is not done here.

use serde_json::Value;

/// the keys of one float track: (property path, key count, first / last frame at 60 fps, lowest / highest value, default)
#[derive(Debug, PartialEq)]
pub struct Track {
    pub property: String,
    pub keys: usize,
    pub first: Option<f64>,
    pub last: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub default: Option<f64>,
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim_start_matches('+').parse().ok(),
        _ => None,
    }
}

/// every float track (MovieSceneFloatTrack) of the asset's exports, with its first section's curve
pub fn tracks(j: &Value) -> Vec<Track> {
    let Some(all) = j.as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for o in all.iter().filter(|o| o["Type"] == "MovieSceneFloatTrack") {
        let p = &o["Properties"];
        let property = p["PropertyBinding"]["PropertyPath"].as_str().or(p["PropertyBinding"]["PropertyName"].as_str()).unwrap_or("?").to_string();
        // the section is the export whose outer is this track
        let own = format!(".{}'", o["Name"].as_str().unwrap_or("?"));
        let sec = all.iter().find(|s| s["Type"] == "MovieSceneFloatSection" && s["Outer"]["ObjectName"].as_str().is_some_and(|n| n.ends_with(&own)));
        let c = sec.map(|s| &s["Properties"]["FloatCurve"]);
        let times: Vec<f64> = c.and_then(|c| c["Times"].as_array()).map(|a| a.iter().filter_map(|t| num(&t["Value"])).collect()).unwrap_or_default();
        let vals: Vec<f64> = c.and_then(|c| c["Values"].as_array()).map(|a| a.iter().filter_map(|v| num(&v["Value"])).collect()).unwrap_or_default();
        // ticks of 1/60000 s -> frames at 60 fps
        let tick = c.and_then(|c| num(&c["TickResolution"]["Numerator"])).unwrap_or(60000.0);
        let frame = |t: f64| t / tick * 60.0;
        out.push(Track {
            property,
            keys: times.len(),
            first: times.first().map(|t| frame(*t)),
            last: times.last().map(|t| frame(*t)),
            min: vals.iter().copied().reduce(f64::min),
            max: vals.iter().copied().reduce(f64::max),
            default: c.filter(|c| c["bHasDefaultValue"] == true).and_then(|c| num(&c["DefaultValue"])),
        });
    }
    out
}

/// the text `--cam` prints
pub fn summary(j: &Value) -> String {
    let all = j.as_array().cloned().unwrap_or_default();
    let mut s = String::new();
    for o in all.iter().filter(|o| o["Type"] == "CineCameraComponent" || o["Type"] == "CameraComponent") {
        let p = &o["Properties"];
        s.push_str(&format!("camera {}\n", o["Name"].as_str().unwrap_or("")));
        for k in ["FieldOfView", "AspectRatio", "CustomNearClippingPlane"] {
            if let Some(v) = num(&p[k]) {
                s.push_str(&format!("  {k} {v}\n"));
            }
        }
        for k in ["Filmback", "LensSettings", "FocusSettings"] {
            if !p[k].is_null() {
                s.push_str(&format!("  {k} {}\n", p[k]));
            }
        }
        if p["Filmback"].is_null() {
            s.push_str("  Filmback: not saved (the class default)\n");
        }
        if let Some(pp) = p["PostProcessSettings"].as_object() {
            let set: Vec<&str> = pp.keys().map(|k| k.as_str()).collect();
            s.push_str(&format!("  PostProcessSettings set: {}\n", set.join(", ")));
        }
    }
    let tr = tracks(j);
    s.push_str(&format!("{} float track(s):\n", tr.len()));
    let f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or("-".into());
    for t in &tr {
        s.push_str(&format!(
            "  {:<34} {:>3} key(s)  frames {}..{}  values {}..{}  default {}\n",
            t.property,
            t.keys,
            f(t.first),
            f(t.last),
            f(t.min),
            f(t.max),
            f(t.default)
        ));
    }
    for o in all.iter().filter(|o| o["Type"] == "MovieScene3DTransformTrack") {
        s.push_str(&format!("transform track {}\n", o["Name"].as_str().unwrap_or("")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asset() -> Value {
        json!([
            {"Type": "LevelSequence", "Name": "Pl99_x_cam"},
            {"Type": "CineCameraComponent", "Name": "CameraComponent", "Properties": {"FieldOfView": 37.5, "AspectRatio": 1.7777778, "PostProcessSettings": {"BloomIntensity": 2.0}}},
            {"Type": "MovieSceneFloatTrack", "Name": "MovieSceneFloatTrack_5", "Properties": {"PropertyBinding": {"PropertyName": "CurrentFocalLength", "PropertyPath": "CurrentFocalLength"}}},
            {"Type": "MovieSceneFloatTrack", "Name": "MovieSceneFloatTrack_6", "Properties": {"PropertyBinding": {"PropertyName": "A", "PropertyPath": "FocusSettings.A"}}},
            {"Type": "MovieSceneFloatSection", "Name": "S", "Outer": {"ObjectName": "MovieSceneFloatTrack'X:MovieScene_0.MovieSceneFloatTrack_5'"}, "Properties": {"FloatCurve": {"Times": [{"Value": 0}, {"Value": 1000}, {"Value": 12000}], "Values": [{"Value": 43.5}, {"Value": 40.0}, {"Value": 25.0}], "DefaultValue": "+0", "bHasDefaultValue": false, "TickResolution": {"Numerator": 60000, "Denominator": 1}}}},
            {"Type": "MovieSceneFloatSection", "Name": "S2", "Outer": {"ObjectName": "MovieSceneFloatTrack'X:MovieScene_0.MovieSceneFloatTrack_6'"}, "Properties": {"FloatCurve": {"Times": [], "Values": [], "DefaultValue": 2.8, "bHasDefaultValue": true, "TickResolution": {"Numerator": 60000, "Denominator": 1}}}}
        ])
    }

    #[test]
    fn reads_tracks_and_lens() {
        let t = tracks(&asset());
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].property.as_str(), t[0].keys, t[0].first, t[0].last, t[0].min, t[0].max, t[0].default), ("CurrentFocalLength", 3, Some(0.0), Some(12.0), Some(25.0), Some(43.5), None));
        assert_eq!((t[1].property.as_str(), t[1].keys, t[1].default), ("FocusSettings.A", 0, Some(2.8)));
        let s = summary(&asset());
        assert!(s.contains("FieldOfView 37.5") && s.contains("Filmback: not saved") && s.contains("BloomIntensity"), "{s}");
        assert!(s.contains("CurrentFocalLength") && s.contains("2 float track(s)"), "{s}");
    }
}
