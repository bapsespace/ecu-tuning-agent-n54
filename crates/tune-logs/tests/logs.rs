//! Small made-up logs: no real log or VIN is in this repository.

use tune_logs::{
    cell_stats, find_pulls, fsum, percentile, samples, scrub, Grid, Log, LogError, Mask, Outside,
    Preset,
};

/// Not a real VIN, only the shape of one.
const VIN: &str = "ZZZTEST0FAKE12345";

const HEADER: &str = "Time,Accel Ped. Pos. (%),RPM (RPM),Boost (PSI),Boost target (PSI),Lambda bank 1 (AFR),Lambda bank 2 (AFR),Cyl1 Timing Cor (*),IAT (*F),MHD 5.18 IKM0S IKM0S test.bin";

fn mhd(rows: &[String]) -> Vec<u8> {
    let mut text =
        format!("\u{feff}#Encoding: UTF-8\r\n#Ecu CALID: \r\n#VIN: {VIN}\r\n{HEADER}\r\n");
    for r in rows {
        text.push_str(r);
        text.push_str("\r\n");
    }
    text.into_bytes()
}

fn row(t: f64, ped: f64, rpm: f64) -> String {
    format!("{t},{ped},{rpm},10,12,12.5,37.4,-1.5,212,0")
}

#[test]
fn reads_mhd_channels_units_and_invalid_lambda() {
    let log = Log::parse("a.csv", &mhd(&[row(5.0, 100.0, 3000.0)])).expect("parses");
    let names: Vec<&str> = log.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "accel_ped_pos",
            "rpm",
            "boost",
            "boost_target",
            "lambda_b1",
            "lambda_b2",
            "cyl1_timing_cor",
            "iat"
        ]
    );
    assert_eq!(log.ecu.as_deref(), Some("IKM0S"));
    assert_eq!(log.bin_name.as_deref(), Some("IKM0S test.bin"));
    assert_eq!(log.time, [5.0]);
    let lambda = log.channel("lam2").expect("alias");
    assert!(lambda.values[0].is_nan());
    assert_eq!(lambda.raw.as_ref().map(|r| r[0]), Some(37.4));
    let iat = log.channel("iat").expect("iat");
    assert_eq!((iat.unit.as_str(), iat.values[0]), ("degC", 100.0));
}

#[test]
fn bad_lines_are_noted_with_their_number() {
    let data = mhd(&[
        row(0.0, 1.0, 1.0),
        format!("0.1,{VIN},1,1,1,1,1,1,1,0"),
        ",1,1,1,1,1,1,1,1,0".into(),
        row(0.2, 1.0, 1.0),
        "0.3,1,2".into(),
    ]);
    let log = Log::parse("a.csv", &data).expect("parses");
    assert_eq!(log.rows(), 2);
    let lines: Vec<usize> = log.skipped.iter().map(|s| s.line).collect();
    assert_eq!(lines, [6, 7, 9]);
    assert!(!format!("{log:?}").contains(VIN));
}

#[test]
fn no_vin_survives() {
    let name = format!("2026-01-02 03_04_05 {VIN}.csv");
    let stamped = String::from_utf8(mhd(&[row(0.0, 1.0, 1.0)]))
        .expect("utf-8")
        .replace("test.bin", &format!("car_{}.bin", VIN.to_lowercase()))
        .replace("RPM (RPM)", &format!("RPM {VIN}"));
    let log = Log::parse(&name, stamped.as_bytes()).expect("parses");
    for text in [
        format!("{log:?}"),
        serde_json::to_string(&log).expect("serialises"),
    ] {
        assert!(!text.to_uppercase().contains(VIN), "{text}");
    }
    let error =
        Log::parse(&name, format!("#VIN: {VIN}\n{VIN},1\n").as_bytes()).expect_err("no header");
    assert!(!format!("{error} {error:?}").contains(VIN));
    assert!(matches!(error, LogError::NoHeader { .. }));
    assert_eq!(scrub(&format!("x_{VIN}_y")), "x__y");
    assert_eq!(
        scrub("throttle-limit-calibration-ceiling-fix"),
        "throttle-limit-calibration-ceiling-fix"
    );
}

#[test]
fn n54logger_keeps_its_units_and_skips_comments() {
    let text = "#N54Logger v0.26 (read-only)\n#Started: 2020-01-31 20:05:26  unix_ms=1\ntime_ms,unix_ms,Engine speed [n] (rpm),\"Boost abs, twin [put] (hPa)\",Knock retard cyl 1 [iga_adj_knk[0]] (\u{b0}CRK),mark\n1000,5,900,1013.2,-0.75,0\n1100,6,910,1014,0,0\n#Duration 1\n1200,7,9";
    let log = Log::parse("n54log-20200131-200410.csv", text.as_bytes()).expect("parses");
    assert_eq!(log.time, [1.0, 1.1]);
    assert_eq!(log.label(), "2020-01-31 20_05_26");
    assert_eq!(log.ecu, None);
    let names: Vec<(&str, &str)> = log
        .channels
        .iter()
        .map(|c| (c.name.as_str(), c.unit.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("rpm", "rpm"),
            ("boost_abs_twin", "hPa"),
            ("cyl1_timing_cor", "deg crank"),
            ("mark", "")
        ]
    );
    assert_eq!(log.skipped_total, 1);
}

#[test]
fn a_pull_needs_pedal_rising_rpm_and_no_gap() {
    let mut rows: Vec<String> = (0..30)
        .map(|i| row(f64::from(i) * 0.1, 100.0, 3000.0 + f64::from(i) * 50.0))
        .collect();
    // after a 5 s gap a second stretch, too short to count
    rows.extend((0..10).map(|i| row(8.0 + f64::from(i) * 0.1, 100.0, 5000.0 + f64::from(i))));
    let logs = [Log::parse("a.csv", &mhd(&rows)).expect("parses")];
    let pulls = find_pulls(&logs);
    assert_eq!(pulls.len(), 1);
    let p = &pulls[0];
    assert_eq!((p.start, p.end), (0, 30));
    assert_eq!((p.rpm_from, p.rpm_to), (Some(3000.0), Some(4450.0)));
    assert_eq!(p.boost_error_mean, Some(2.0));
    assert_eq!(p.knock[0], Some(-1.5));
    assert_eq!(p.knock[1], None);
    assert_eq!((p.lambda_min, p.rail_min), (Some(12.5), None));
    let wot = Mask::preset(&logs[0], Preset::Wot).expect("has a pedal");
    assert_eq!(wot.runs(&logs[0]), [0..30, 30..40]);
    assert_eq!(wot.not().count(), 0);
    assert!(Mask::preset(&logs[0], Preset::SteadyBoost).is_err());
}

#[test]
fn cells_work_on_descending_and_repeated_axes() {
    let rows: Vec<String> = [1000.0, 1500.0, 2000.0, 9000.0]
        .iter()
        .enumerate()
        .map(|(i, &rpm)| row(i as f64 * 0.1, 0.0, rpm))
        .collect();
    let log = Log::parse("a.csv", &mhd(&rows)).expect("parses");
    let grid = Grid {
        x: vec![2000.0, 1000.0, 1000.0],
        y: vec![0.0],
    };
    let get = |outside| {
        samples(
            0,
            &log,
            &grid,
            Some("rpm"),
            None,
            Some("rpm"),
            None,
            outside,
        )
        .expect("channels")
    };
    assert_eq!(get(Outside::Drop).len(), 3);
    let cells = cell_stats(&grid, &get(Outside::Clamp));
    assert_eq!(cells.len(), 2);
    // 1500 lies on the edge: it belongs to the smaller breakpoint (first of the repeated ones)
    let low = cells[1].nearest.as_ref().expect("nearest");
    assert_eq!((cells[1].col, low.n, low.visits), (1, 2, 1));
    assert_eq!(
        (low.mean, low.median, low.std),
        (1250.0, 1250.0, Some(125000f64.sqrt()))
    );
    let high = cells[0].bilinear.as_ref().expect("bilinear");
    assert_eq!((high.n, high.samples), (2.5, 3));
    let bad = Grid {
        x: vec![f64::NAN],
        y: vec![0.0],
    };
    assert!(cell_stats(&bad, &get(Outside::Clamp)).is_empty());
}

#[test]
fn sums_and_percentiles() {
    assert_eq!(fsum([1e100, 1.0, -1e100]), 1.0);
    assert_eq!(fsum([0.1; 10]), 1.0);
    assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 50.0), 2.5);
}

#[test]
fn junk_never_panics() {
    let pieces: &[&str] = &[
        "Time,",
        "time_ms,unix_ms,",
        "#N54Logger ",
        "\n",
        ",",
        "\"",
        "[",
        "]",
        "(",
        ")",
        " ",
        "MHD ",
        "1",
        "nan",
        "inf",
        "-",
        "é",
        "\r",
        "#",
        ":",
        "Started: ",
    ];
    let mut seed = 1u64;
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..(seed % 30) {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        if let Ok(log) = Log::parse("j.csv", text.as_bytes()) {
            let logs = [log];
            find_pulls(&logs);
        }
    }
}
