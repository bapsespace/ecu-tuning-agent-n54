//! Writes the made-up car to a folder, for the pictures in the README (`tools/readme_pictures.sh`).

mod common;

use common::*;

#[test]
#[ignore = "only for the README's pictures; needs N54TUNE_DEMO"]
fn write_the_demo_car() {
    let out = std::path::PathBuf::from(std::env::var_os("N54TUNE_DEMO").expect("set N54TUNE_DEMO to a folder"));
    std::fs::create_dir_all(&out).unwrap();
    let car = Car::new("demo");
    for (from, to) in [(car.path("car.xdf"), "demo.xdf"), (car.bin(), "demo.bin")] {
        std::fs::copy(from, out.join(to)).unwrap();
    }
    for (from, to) in [("knock1.csv", "drive1.csv"), ("knock2.csv", "drive2.csv")] {
        let log = std::fs::read_to_string(car.path(from)).unwrap();
        std::fs::write(out.join(to), livelier(&log)).unwrap();
    }
}

/// The made-up log with curves instead of flat lines, so that its graph looks like a drive. The knock stays as it is.
fn livelier(log: &str) -> String {
    let mut out = String::new();
    let mut since = 0; // rows into the pull
    for (i, line) in log.lines().enumerate() {
        let mut f: Vec<String> = line.split(',').map(String::from).collect();
        if f.len() > 20 && f[0].parse::<f64>().is_ok() {
            let wave = (i as f64 * 0.9).sin();
            if f[4] == "99" {
                let spool = 1.0 - (-(since as f64) / 4.0).exp();
                f[7] = format!("{:.1}", 6.0 + 12.0 * spool + 0.2 * wave);
                f[2] = format!("{:.1}", 120.0 + 69.0 * spool + 0.6 * wave);
                f[18] = format!("{:.1}", 62.0 - 22.0 * spool + 0.8 * wave);
                f[12] = format!("{:.0}", 2300.0 - 120.0 * spool + 25.0 * wave);
                since += 1;
            } else {
                since = 0;
            }
        }
        out += &f.join(",");
        out += "\r\n";
    }
    out
}
