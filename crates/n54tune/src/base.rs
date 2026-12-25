//! The starting files for a car whose owner has none: found from the ECU id in one of its logs, fetched from the
//! public repo they come from and checked byte for byte. They are not part of this program and not redistributed
//! with it: that repo has no licence, and the bins hold BMW's software.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tune_rules::{CarProfile, Fuel, Injectors, MapSensor, Turbo};

use crate::error::{refuse, Error, Result};
use crate::store::{read_input, sha256, Project};
use crate::system;

/// Where the files come from, to name it.
pub const SOURCE: &str = "https://github.com/dmacpro91/BMW-XDFs";
/// The state of that repo the hashes below belong to.
const COMMIT: &str = "54af7a610fc9df0270f4796feb16eceae36a9003";

/// ECU id, hash of `<id>.xdf`, hash of `<id>_MapSwitchBase.bin`. The repo's `_original.bin` files are left out on
/// purpose: these XDFs describe MHD+ tunes, and in the original bins the tables of maps 2 to 4 hold other data.
const FILES: [(&str, &str, &str); 4] = [
    (
        "I8A0S",
        "5ccfc30f6eb2cc00a54a64d320f0932fb39031d9269c78e0bb6ce0403e2f650b",
        "7ac14a670133289ce1eb9b100e44a8af0f4b51047a3488db576db48dded21650",
    ),
    (
        "IJE0S",
        "b470e0fbf350138b6807910b9c384682455dca8901169b3583136ef6bbac5a44",
        "013664fd257eaca06fb2124dca3a7f08335c39f4761e77eb3a64551e8fb0b484",
    ),
    (
        "IKM0S",
        "877ab233b5618fac82bd298151acbab874a7d77b365d73366271f11953e8c783",
        "128684534d13ae2bf5e3c93a0113400bd37ff8a5faa85dd36f835b3ea7544f64",
    ),
    (
        "INA0S",
        "474412f47edb9f668cfd55de45686f10d3b9444be4fed4aeaedab188a3937f15",
        "cb4de14f853984e73d3ddbaa4bdacfd059d0435a61ddb6117e6741328c8b9efd",
    ),
];

/// The XDF and the base bin of one ECU version, on this computer.
pub struct Files {
    /// The definition.
    pub xdf: PathBuf,
    /// The bin to flash first.
    pub bin: PathBuf,
}

/// Gets both files for this ECU id into `folder`, or finds them there. Only files with the known hash are kept.
pub fn files(folder: &Path, ecu: &str) -> Result<Files> {
    let Some((id, xdf, bin)) = FILES.iter().find(|f| f.0 == ecu) else {
        let known: Vec<&str> = FILES.iter().map(|f| f.0).collect();
        return refuse(format!(
            "there are no starting files for ECU software {ecu:?}; known are {}. With an own XDF and the bin that is in the car: create_project",
            known.join(", ")
        ));
    };
    let folder = folder.join(&COMMIT[..12]);
    std::fs::create_dir_all(&folder).map_err(|e| Error::Io(format!("can't make {}", folder.display()), e))?;
    Ok(Files {
        xdf: one(&folder, &format!("{id}.xdf"), xdf)?,
        bin: one(&folder, &format!("{id}_MapSwitchBase.bin"), bin)?,
    })
}

fn one(folder: &Path, name: &str, hash: &str) -> Result<PathBuf> {
    let path = folder.join(name);
    if read_input(&path).is_ok_and(|d| sha256(&d) == hash) {
        return Ok(path);
    }
    let mut tag = [0u8; 8];
    crate::store::random(&mut tag)?;
    let part = folder.join(format!(".{name}.{}", tag.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    let got = fetch(name, &part).and_then(|()| {
        if sha256(&read_input(&part)?) != hash {
            return Err(Error::Damaged(format!("what came for {name} is not the file this program knows; it was thrown away")));
        }
        system::rename(&part, &path).map_err(|e| Error::Io(format!("can't store {name}"), e))
    });
    if got.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    got.map(|()| path)
}

/// curl is there on Linux, macOS and Windows 10 and later. Nothing about the car is sent, only the file's name is asked for.
fn fetch(name: &str, to: &Path) -> Result<()> {
    let url = format!("https://raw.githubusercontent.com/dmacpro91/BMW-XDFs/{COMMIT}/N54/{name}");
    let done = system::curl()
        // -q first: no ~/.curlrc
        .args(["-q", "--proto", "=https", "--fail", "--silent", "--show-error", "--max-time", "60", "--max-filesize", "4000000", "--output"])
        .arg(to)
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| Error::Io("can't run curl, which fetches the starting files".into(), e))?;
    if !done.status.success() {
        let why = String::from_utf8_lossy(&done.stderr);
        return refuse(format!("{name} could not be fetched from {SOURCE}: {}", why.trim()));
    }
    Ok(())
}

/// Did this project start from one of the base bins above?
pub fn is_base(p: &Project) -> bool {
    FILES.iter().any(|f| f.2 == p.base.sha256)
}

/// Why this car must not run the base bin, or what has to be known first. The base is made for the original parts,
/// so everything that is not surely original stops here.
pub fn unfit(p: &Project) -> Option<String> {
    let car = p.profile.as_ref().filter(|_| p.head == 0 && is_base(p))?;
    let (other, unknown) = misfits(car);
    if !other.is_empty() {
        return Some(format!(
            "Don't flash the base bin: it is made for the original parts, and this car has other {}. It needs a tuner who knows this engine, or a project with \
             the bin that is in the car now.",
            other.join(", ")
        ));
    }
    (!unknown.is_empty()).then(|| {
        format!(
            "Don't flash the base bin yet: find out the {} first and fill it in. The base is made for the original parts.",
            unknown.join(", ")
        )
    })
}

fn misfits(car: &CarProfile) -> (Vec<&'static str>, Vec<&'static str>) {
    let (mut other, mut unknown) = (Vec::new(), Vec::new());
    let mut look = |what, is_unknown: bool, is_fine: bool| {
        if is_unknown {
            unknown.push(what);
        } else if !is_fine {
            other.push(what);
        }
    };
    look("turbos", car.turbo == Turbo::Unknown, car.turbo == Turbo::Stock);
    look("injectors", car.injectors == Injectors::Unknown, car.injectors == Injectors::Stock);
    look("boost (MAP) sensor", car.map_sensor == MapSensor::Unknown, car.map_sensor == MapSensor::Stock);
    look("fuel", car.fuel == Fuel::Unknown, matches!(car.fuel, Fuel::Ron95 | Fuel::Ron98));
    (other, unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_surely_original_parts_fit() {
        let stock = CarProfile {
            turbo: Turbo::Stock,
            injectors: Injectors::Stock,
            map_sensor: MapSensor::Stock,
            fuel: Fuel::Ron98,
            ..CarProfile::default()
        };
        assert_eq!(misfits(&stock), (vec![], vec![]));
        assert_eq!(misfits(&CarProfile::default()).1.len(), 4);
        for (car, what) in [
            (CarProfile { turbo: Turbo::T17, ..stock.clone() }, "turbos"),
            (CarProfile { turbo: Turbo::Other, ..stock.clone() }, "turbos"),
            (CarProfile { injectors: Injectors::Other, ..stock.clone() }, "injectors"),
            (CarProfile { map_sensor: MapSensor::Bar35, ..stock.clone() }, "boost (MAP) sensor"),
            (CarProfile { fuel: Fuel::EthanolBlend, ..stock.clone() }, "fuel"),
        ] {
            assert_eq!(misfits(&car), (vec![what], vec![]));
        }
    }
}
