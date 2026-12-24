//! Small made-up fixtures; no real bins or XDFs.

use tune_core::*;

/// A 2 x 3 table of 16-bit little-endian cells at 0x10 (X/100, limits 0..50), an X axis at 0x20, plus odd tables.
fn xdf() -> Xdf {
    let axis = |id: &str, extra: &str| format!("<XDFAXIS id=\"{id}\">{extra}</XDFAXIS>");
    let table = |title: &str, flags: &str, z: &str| {
        format!(
            "<XDFTABLE flags=\"{flags}\"><title>{title} </title><CATEGORYMEM index=\"0\" category=\"2\"/>{}{}{}</XDFTABLE>",
            axis("x", "<EMBEDDEDDATA mmedtypeflags=\"0x02\" mmedaddress=\"0x20\" mmedelementsizebits=\"8\" mmedcolcount=\"3\"/><indexcount>3</indexcount><embedinfo type=\"1\"/><MATH equation=\"X*100\"><VAR id=\"X\"/></MATH>"),
            axis("y", "<indexcount>2</indexcount><LABEL index=\"0\" value=\"low\"/><LABEL index=\"1\" value=\"2\"/>"),
            axis("z", z),
        )
    };
    let z = |eq: &str| {
        format!("<EMBEDDEDDATA mmedtypeflags=\"0x02\" mmedaddress=\"0x10\" mmedelementsizebits=\"16\" mmedrowcount=\"2\" mmedcolcount=\"3\"/><units>psi</units><min>0</min><max>50</max><MATH equation=\"{eq}\"><VAR id=\"X\"/></MATH>")
    };
    let text = format!(
        "<XDFFORMAT version=\"1.8\"><XDFHEADER><deftitle>T</deftitle><CATEGORY index=\"0x1\" name=\"Boost\"/></XDFHEADER>{}{}{}{}</XDFFORMAT>",
        table("Main", "0x30", &z("X/100")),
        table("Free", "0", &z("X/100")),
        table("Odd", "0", &z("IF(X==0;1;1/X)")),
        table("Broken", "0", &z("THAT(1)")),
    );
    Xdf::parse(text.as_bytes()).expect("fixture parses")
}

fn bin() -> Bin {
    let mut data = vec![0u8; 64];
    data[0x10..0x12].copy_from_slice(&1234u16.to_le_bytes());
    data[0x20..0x23].copy_from_slice(&[1, 2, 3]);
    Bin::from_bytes(data)
}

fn edit(table: &str, value: f64) -> CellEdit {
    CellEdit {
        table: table.into(),
        row: 1,
        col: 2,
        value,
    }
}

#[test]
fn reads_a_table() {
    let x = xdf();
    let t = x.find("main").unwrap();
    assert_eq!(
        (t.id.as_str(), t.rows, t.cols, t.categories.join("/")),
        ("t0", 2, 3, "Boost".into())
    );
    let v = read_table(t, &bin()).unwrap();
    assert_eq!(v.cells[0][0], 12.34);
    assert_eq!(v.text[0], ["12.34", "0.00", "0.00"]);
    assert_eq!(v.x.values, [100.0, 200.0, 300.0]);
    assert_eq!(v.y.text, ["low", "2"]);
    assert!(x.find("t3").unwrap().problem.is_some());
    assert!(read_table(x.find("t3").unwrap(), &bin()).is_err());
    assert_eq!(x.search("boost odd").len(), 1);
}

#[test]
fn ties_go_to_the_odd_neighbour_and_only_the_cell_changes() {
    let x = xdf();
    for (value, raw) in [(0.125, 13), (0.135, 13), (0.145, 15), (0.1451, 15)] {
        let done = apply(&x, &bin(), &[edit("t0", value)]).unwrap();
        assert_eq!(done.changes[0].raw_new, raw, "{value}");
        let changed: Vec<usize> = (0..64).filter(|&i| done.bin.bytes()[i] != bin().bytes()[i]).collect();
        assert_eq!(changed, [0x1A]);
    }
}

#[test]
fn refuses_instead_of_clamping() {
    let x = xdf();
    assert!(apply(&x, &bin(), &[edit("t0", 50.004)]).is_ok());
    for bad in [
        edit("t0", 50.01),
        edit("t0", -0.01),
        edit("t1", 655.36),
        edit("t1", -1.0),
        edit("t1", f64::NAN),
        edit("t1", 1e300),
        edit("t2", 1.0),
        edit("t3", 1.0),
        edit("nothing", 1.0),
        CellEdit {
            table: "t0".into(),
            row: 2,
            col: 0,
            value: 1.0,
        },
    ] {
        assert!(apply(&x, &bin(), &[edit("t0", 1.0), bad.clone()]).is_err(), "{bad:?}");
    }
    assert!(
        apply(&x, &bin(), &[edit("t0", 1.0), edit("t1", 2.0)]).is_err(),
        "two tables on the same bytes must not disagree"
    );
}

#[test]
fn diff_lists_cells_and_uncovered_bytes() {
    let x = xdf();
    let a = bin();
    let mut data = apply(&x, &a, &[edit("t0", 3.0)]).unwrap().bin.bytes().to_vec();
    data[0x3F] = 9;
    let d = diff(&x, &a, &Bin::from_bytes(data));
    assert_eq!(
        (d.tables.len(), d.outside.as_slice(), d.not_compared.len()),
        (3, [0x3F].as_slice(), 1)
    );
    assert_eq!((d.tables[0].cells[0].row, d.tables[0].cells[0].col), (1, 2));
    assert!(diff(&x, &a, &Bin::from_bytes(vec![0; 4])).size_mismatch.is_some());
}

#[test]
fn hostile_input_is_an_error() {
    let deep = format!(
        "<XDFFORMAT>{}{}</XDFFORMAT>",
        "<a>".repeat(300_000),
        "</a>".repeat(300_000)
    );
    assert!(Xdf::parse(deep.as_bytes()).is_err());
    assert!(Xdf::parse(b"<!DOCTYPE x [<!ENTITY a \"aaaa\">]><XDFFORMAT>&a;</XDFFORMAT>").is_err());
    assert!(Xdf::parse(&[0xFF, 0xFE, 0x00]).is_err());
    let z = |attrs: &str, eq: &str| {
        format!("<XDFFORMAT><XDFHEADER/><XDFTABLE><XDFAXIS id=\"x\"/><XDFAXIS id=\"y\"/><XDFAXIS id=\"z\"><EMBEDDEDDATA {attrs}/><MATH equation=\"{eq}\"/></XDFAXIS></XDFTABLE></XDFFORMAT>")
    };
    let parens = "(".repeat(1500);
    for (attrs, eq) in [
        ("mmedaddress=\"0x10\" mmedelementsizebits=\"16\" mmedrowcount=\"999999999\" mmedcolcount=\"999999999\"", "X"),
        ("mmedaddress=\"0x7FFFFFFFFFFFFFF0\" mmedelementsizebits=\"16\"", "X"),
        ("mmedaddress=\"-5\" mmedelementsizebits=\"16\"", "X"),
        ("mmedaddress=\"0\" mmedelementsizebits=\"16\" mmedcolcount=\"9\" mmedmajorstridebits=\"9000000000000000000\"", "X"),
        ("mmedaddress=\"0\" mmedelementsizebits=\"1000000\"", "X"),
        ("mmedaddress=\"0\" mmedelementsizebits=\"16\"", parens.as_str()),
    ] {
        let x = Xdf::parse(z(attrs, eq).as_bytes()).unwrap();
        assert!(read_table(&x.tables()[0], &bin()).is_err(), "{attrs}");
        assert!(apply(&x, &bin(), &[CellEdit { table: "t0".into(), row: 0, col: 0, value: 1.0 }]).is_err()
                || attrs.contains("9000000000000000000"), "{attrs}");
    }
}

#[test]
fn write_new_never_overwrites() {
    let dir = std::env::temp_dir().join(format!("tune-core-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("new.bin");
    write_new(&bin(), &path).unwrap();
    assert_eq!(Bin::load(&path).unwrap().bytes(), bin().bytes());
    assert!(write_new(&Bin::from_bytes(vec![1]), &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bin().bytes());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
