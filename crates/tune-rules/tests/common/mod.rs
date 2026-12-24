//! A made-up car: an XDF and a bin with the tables the rules use, and logs built row by row.
//! No real bins, XDFs or logs.
#![allow(dead_code)]

pub mod real;

use tune_core::{apply, read_table, Bin, CellEdit, TableView, Xdf};
use tune_logs::{Channel, Log};
use tune_rules::*;

pub const ECU: &str = "IKM0S";
const SIZE: usize = 0x2_4000;

pub const TIMING_LOAD: [f64; 16] = [
    10., 14., 18., 24., 31., 38., 48., 62., 77., 92., 108., 130., 151., 174., 195., 215.,
];
pub const TIMING_RPM: [f64; 20] = [
    400., 600., 800., 1000., 1200., 1450., 1700., 2100., 2500., 3000., 3400., 4000., 4450., 5050., 5450., 5900., 6200.,
    6400., 6700., 6900.,
];
pub const SCALAR_LOAD: [f64; 16] = [
    25., 32., 39., 48., 62., 75., 92., 107., 121., 133., 145., 157., 170., 185., 202., 218.,
];
pub const SCALAR_RPM: [f64; 16] = [
    600., 1100., 1600., 2100., 2600., 3000., 3400., 3900., 4400., 4900., 5400., 5800., 6100., 6400., 6700., 6900.,
];
pub const LOAD_RPM: [f64; 16] = [
    900., 1310., 1720., 2130., 2540., 2950., 3360., 3770., 4180., 4590., 5000., 5410., 5820., 6230., 6640., 7050.,
];

/// One axis or cell block: values and the formula `X/div`.
struct Block {
    values: Vec<f64>,
    div: f64,
    bits: usize,
    signed: bool,
}

fn block(values: &[f64], div: f64) -> Block {
    Block {
        values: values.to_vec(),
        div,
        bits: 16,
        signed: false,
    }
}

struct Table {
    title: &'static str,
    units: &'static str,
    x: Option<Block>,
    y: Option<Block>,
    rows: usize,
    cols: usize,
    z: Block,
}

fn grid(rows: usize, cols: usize, f: impl Fn(usize, usize) -> f64) -> Vec<f64> {
    (0..rows)
        .flat_map(|r| (0..cols).map(move |c| (r, c)))
        .map(|(r, c)| f(r, c))
        .collect()
}

fn tables() -> Vec<Table> {
    let mut out = Vec::new();
    for title in ["Timing (Main)", "Timing (Map 2)", "Timing (Map 3)", "Timing (Map 4)"] {
        // map 4 has its own timing
        let extra = if title.ends_with("4)") { 1.0 } else { 0.0 };
        out.push(Table {
            title,
            units: "Ignition Adv (Deg)",
            x: Some(block(&TIMING_LOAD, 100.)),
            y: Some(block(&TIMING_RPM, 1.)),
            rows: 20,
            cols: 16,
            z: Block {
                values: grid(20, 16, |r, c| 30.0 - 2.0 * c as f64 + 0.5 * r as f64 + extra),
                div: 2.,
                bits: 8,
                signed: true,
            },
        });
    }
    for (title, extra) in [
        ("Fuel Scalar", 0.0),
        ("Fuel Scalar (Map 2)", 0.004),
        ("Fuel Scalar (Map 3)", 0.008),
        ("Fuel Scalar (Map 4)", 0.24),
        ("Fuel Scalar (E85)", 0.0),
    ] {
        out.push(Table {
            title,
            units: "Factor",
            x: Some(block(&SCALAR_LOAD, 100.)),
            y: Some(block(&SCALAR_RPM, 1.)),
            rows: 16,
            cols: 16,
            z: block(
                &grid(16, 16, |r, c| 1.05 + 0.01 * ((r * 7 + c * 3) % 11) as f64 + extra),
                32768.,
            ),
        });
    }
    let lambda_load: Vec<f64> = (0..17).map(|i| 12.0 + 12.9 * i as f64).collect();
    let lambda_rpm: Vec<f64> = (0..18).map(|i| 550.0 + 375.0 * i as f64).collect();
    for title in ["Fuel (Main)", "Fuel (Map 2)", "Fuel (Map 3)", "Fuel (Map 4)"] {
        out.push(Table {
            title,
            units: "AFR",
            x: Some(block(&lambda_load, 100.)),
            y: Some(block(&lambda_rpm, 1.)),
            rows: 18,
            cols: 17,
            z: block(&grid(18, 17, |_, c| if c < 9 { 1.0 } else { 0.8 }), 4096.),
        });
    }
    for (title, peak) in [
        ("Load Target per Gear", 156.0),
        ("Load Target per Gear (Map 2)", 190.0),
        ("Load Target per Gear (Map 3)", 200.0),
        ("Load Target per Gear (Map 4)", 100.0),
    ] {
        let curve = title == "Load Target per Gear";
        out.push(Table {
            title,
            units: "Load Act.",
            x: Some(block(&LOAD_RPM, 1.)),
            y: None,
            rows: 6,
            cols: 16,
            z: block(
                &grid(6, 16, |_, c| if curve { peak - 3.6 * c as f64 } else { peak }),
                100.,
            ),
        });
    }
    let maf: Vec<f64> = (0..16).map(|i| 40.0 + 36.0 * i as f64).collect();
    let setpoint: Vec<f64> = (0..20).map(|i| 0.95 + 0.12 * i as f64).collect();
    out.push(Table {
        title: "WGDC (Base)",
        units: "WGDC",
        x: Some(block(&maf, 64.)),
        y: Some(block(&setpoint, 16384.)),
        rows: 20,
        cols: 16,
        z: block(&grid(20, 16, |r, c| 5.0 + 1.5 * r as f64 + c as f64), 655.35),
    });
    let percent: Vec<f64> = (0..10).map(|i| 100.0 / 9.0 * i as f64).collect();
    let air: Vec<f64> = (0..14).map(|i| 40.0 * i as f64).collect();
    out.push(Table {
        title: "WGDC to WGDC Position",
        units: "",
        x: Some(block(&percent, 655.35)),
        y: Some(block(&air, 100.)),
        rows: 14,
        cols: 10,
        z: block(&grid(14, 10, |_, c| percent[c]), 655.35),
    });
    let back: Vec<f64> = (0..8).map(|i| 100.0 / 7.0 * i as f64).collect();
    out.push(Table {
        title: "WGDC Position back to WGDC",
        units: "WGDC%",
        x: Some(block(&back, 655.35)),
        y: None,
        rows: 1,
        cols: 8,
        z: block(&back.iter().map(|v| v / 10.0).collect::<Vec<_>>(), 655.35),
    });
    out.push(Table {
        title: "Fuel Pressure Target (Homo)",
        units: "Fuel Pressure (MPa)",
        x: Some(block(&[1000., 1600., 2100., 3100., 3900., 4600., 5100., 6900.], 1.)),
        y: Some(block(&[20., 35., 48., 62., 80., 98., 118., 140.], 100.)),
        rows: 8,
        cols: 8,
        z: block(&grid(8, 8, |r, _| 5.0 + 1.5 * r as f64), 1638.),
    });
    for (title, value) in [("WGDC Limit", 80.0), ("Boost Ceiling", 26.0)] {
        out.push(Table {
            title,
            units: "",
            x: None,
            y: None,
            rows: 1,
            cols: 1,
            z: block(&[value], 100.),
        });
    }
    for (title, limit) in [
        ("Rev Limit by Gear Ceiling (MT)", 6900.0),
        ("Rev Limit by Gear Ceiling (AT)", 7050.0),
    ] {
        out.push(Table {
            title,
            units: "RPM",
            x: None,
            y: None,
            rows: 1,
            cols: 9,
            z: block(&[limit; 9], 1.),
        });
    }
    for (title, cols) in [
        ("WGDC Adder (Airflow)", 6),
        ("WGDC D-Factor Multiplier", 12),
        ("WGDC Ceiling (Adder)", 6),
        ("WGDC P-Factor", 12),
        ("WGDC I-Factor", 12),
        ("WGDC D-Factor", 14),
    ] {
        out.push(Table {
            title,
            units: "",
            x: None,
            y: None,
            rows: 1,
            cols,
            z: block(&vec![1.0; cols], 100.),
        });
    }
    out
}

fn embed(b: &Block, at: usize, rows: Option<usize>, cols: usize) -> String {
    let flags = 2 + usize::from(b.signed);
    let rows = rows.map_or(String::new(), |r| format!(" mmedrowcount=\"{r}\""));
    format!(
        "<EMBEDDEDDATA mmedtypeflags=\"0x{flags:02X}\" mmedaddress=\"0x{at:X}\" mmedelementsizebits=\"{}\"{rows} mmedcolcount=\"{cols}\"/>",
        b.bits
    )
}

/// The made-up XDF and bin. Every cell is stored where the next free byte is.
pub fn car_files() -> (Xdf, Bin) {
    let mut data = vec![0u8; SIZE];
    data[0x1FC07..0x1FC0C].copy_from_slice(ECU.as_bytes());
    let mut at = 0x100;
    let mut put = |b: &Block| {
        let start = at;
        for v in &b.values {
            let raw = (v * b.div).round() as i64;
            let n = b.bits / 8;
            data[at..at + n].copy_from_slice(&raw.to_le_bytes()[..n]);
            at += n;
        }
        assert!(at < 0x1FC00);
        start
    };
    let mut text = String::from("<XDFFORMAT version=\"1.8\"><XDFHEADER><deftitle>Made up</deftitle></XDFHEADER>");
    for t in tables() {
        let mut axis = |id: &str, b: &Option<Block>, n: usize| {
            match b {
            Some(b) => format!(
                "<XDFAXIS id=\"{id}\">{}<indexcount>{n}</indexcount><embedinfo type=\"1\"/><MATH equation=\"X/{}\"><VAR id=\"X\"/></MATH></XDFAXIS>",
                embed(b, put(b), None, n),
                b.div
            ),
            None => {
                let labels: String = (0..n)
                    .map(|i| format!("<LABEL index=\"{i}\" value=\"{}\"/>", i + 1))
                    .collect();
                format!("<XDFAXIS id=\"{id}\"><indexcount>{n}</indexcount>{labels}</XDFAXIS>")
            }
        }
        };
        let (x, y) = (axis("x", &t.x, t.cols), axis("y", &t.y, t.rows));
        let z = embed(&t.z, put(&t.z), Some(t.rows), t.cols);
        text += &format!(
            "<XDFTABLE flags=\"0x30\"><title>{}</title>{x}{y}<XDFAXIS id=\"z\">{z}<units>{}</units><MATH equation=\"X/{}\"><VAR id=\"X\"/></MATH></XDFAXIS></XDFTABLE>",
            t.title, t.units, t.z.div
        );
    }
    text += "</XDFFORMAT>";
    (Xdf::parse(text.as_bytes()).expect("made-up XDF"), Bin::from_bytes(data))
}

/// A fully known, modified car: nothing in the way.
pub fn car() -> CarProfile {
    CarProfile {
        turbo: Turbo::T17,
        hpfp: Part::Stock,
        lpfp: Part::Upgraded,
        injectors: Injectors::Stock,
        fuel: Fuel::Ron95,
        map_sensor: MapSensor::Bar35,
        bottom_end: BottomEnd::Built,
        gearbox: Gearbox::Manual,
        slot: Some(2),
        cats: Cats::Yes,
        mods: Vec::new(),
        changed_on: None,
    }
}

pub fn edit(table: &str, row: usize, col: usize, value: f64) -> CellEdit {
    CellEdit {
        table: table.into(),
        row,
        col,
        value,
    }
}

pub fn table(xdf: &Xdf, bin: &Bin, title: &str) -> TableView {
    read_table(xdf.find(title).unwrap(), bin).unwrap()
}

pub fn changed(xdf: &Xdf, bin: &Bin, edits: &[CellEdit]) -> Bin {
    apply(xdf, bin, edits).unwrap().bin
}

/// One log row. The default is a healthy full-throttle pull in map 2 of the made-up car.
#[derive(Clone, Debug)]
pub struct Row {
    pub rpm: f64,
    pub load: f64,
    pub load_req: f64,
    pub pedal: f64,
    pub throttle: f64,
    pub gear: f64,
    pub boost: f64,
    pub target: f64,
    pub ambient: f64,
    pub iat: f64,
    pub coolant: f64,
    pub rail: f64,
    pub low: f64,
    /// Lambda as AFR, bank 1 and 2.
    pub afr: [f64; 2],
    pub stft: [f64; 2],
    pub duty: f64,
    pub base: f64,
    pub maf_req: f64,
    pub torque: f64,
    pub cyl: [f64; 6],
}

impl Default for Row {
    fn default() -> Row {
        Row {
            rpm: 5000.0,
            load: 189.0,
            load_req: 190.0,
            pedal: 99.0,
            throttle: 82.0,
            gear: 3.0,
            boost: 18.0,
            target: 18.0,
            ambient: 14.5,
            iat: 25.0,
            coolant: 92.0,
            rail: 2300.0,
            low: 72.0,
            afr: [11.76, 11.76],
            stft: [1.0, 1.0],
            duty: 40.0,
            base: 40.0,
            maf_req: 390.0,
            torque: 500.0,
            cyl: [0.0; 6],
        }
    }
}

/// Part throttle between pulls.
pub fn cruise() -> Row {
    Row {
        rpm: 2500.0,
        load: 50.0,
        load_req: 50.0,
        pedal: 20.0,
        throttle: 20.0,
        boost: -5.0,
        target: 0.0,
        afr: [14.7, 14.7],
        rail: 1200.0,
        duty: 0.0,
        base: 0.0,
        maf_req: 80.0,
        torque: 100.0,
        ..Row::default()
    }
}

/// A 10 Hz log of these rows.
pub fn log(name: &str, rows: &[Row]) -> Log {
    let time = (0..rows.len()).map(|i| i as f64 / 10.0).collect();
    let ch = |name: &str, unit: &str, f: &dyn Fn(&Row) -> f64| Channel::new(name, unit, rows.iter().map(f).collect());
    let mut channels = vec![
        ch("rpm", "rpm", &|r| r.rpm),
        ch("load_actual", "", &|r| r.load),
        ch("load_req", "", &|r| r.load_req),
        ch("accel_ped_pos", "%", &|r| r.pedal),
        ch("throttle", "", &|r| r.throttle),
        ch("gear", "-", &|r| r.gear),
        ch("boost", "psi", &|r| r.boost),
        ch("boost_target", "psi", &|r| r.target),
        ch("amb_pressure", "psi", &|r| r.ambient),
        ch("iat", "degC", &|r| r.iat),
        ch("coolant", "degC", &|r| r.coolant),
        ch("rail_pressure", "psi", &|r| r.rail),
        ch("fuel_low_pressure", "psi", &|r| r.low),
        ch("lambda_b1", "AFR", &|r| r.afr[0]),
        ch("lambda_b2", "AFR", &|r| r.afr[1]),
        ch("stft_b1", "%", &|r| r.stft[0]),
        ch("stft_b2", "%", &|r| r.stft[1]),
        ch("wgdc_after_pid", "%", &|r| r.duty),
        ch("wgdc_base", "%", &|r| r.base),
        ch("maf_req_wgdc", "g/s", &|r| r.maf_req),
        ch("torque_actual", "Nm", &|r| r.torque),
    ];
    for i in 0..6 {
        channels.push(ch(&format!("cyl{}_timing_cor", i + 1), "deg", &|r| r.cyl[i]));
    }
    let mut log = Log::new(name, time, channels);
    log.ecu = Some(ECU.into());
    log
}

/// `n` pulls of 3 s with 2 s of cruise around each; `change` may alter any row (pull number, row in the pull).
pub fn pulls(n: usize, change: impl Fn(usize, usize, &mut Row)) -> Vec<Row> {
    let mut out = vec![cruise(); 20];
    for p in 0..n {
        for i in 0..30 {
            let mut r = Row {
                rpm: 4000.0 + 80.0 * i as f64,
                ..Row::default()
            };
            change(p, i, &mut r);
            out.push(r);
        }
        out.extend(vec![cruise(); 20]);
    }
    out
}

/// Three healthy pulls.
pub fn healthy(name: &str) -> Log {
    log(name, &pulls(3, |_, _, _| {}))
}

pub fn source<'a>(log: &'a Log, bin: &'a Bin) -> LogSource<'a> {
    LogSource { log, bin: Some(bin) }
}

pub fn input<'a>(xdf: &'a Xdf, bin: &'a Bin, sources: &'a [LogSource<'a>], car: &'a CarProfile) -> Input<'a> {
    Input {
        xdf,
        bin,
        sources,
        car,
        wish: None,
        approved: None,
        timing_taken: &[],
    }
}

pub fn names(v: &[Violation]) -> Vec<&str> {
    v.iter().map(|v| v.limit.as_str()).collect()
}
