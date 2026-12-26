//! COM plumbing checked against `Scripting.FileSystemObject`, which every
//! Windows installation registers. SolidCAM itself is never started here.

use std::path::Path;

use cam_solidcam::automation::{open, open_part, status};

#[test]
fn unregistered_server_is_reported() {
    let id = "CamWorkshop.NoSuchServer";
    assert!(status(id).unwrap_err().is_not_registered());
    assert!(open_part(id).unwrap_err().is_not_registered());
    assert!(
        open(id, Path::new("x.prz"))
            .unwrap_err()
            .is_not_registered()
    );
}

#[cfg(windows)]
#[test]
fn dispatch_calls_round_trip() {
    use cam_solidcam::dispatch::{Variant, with_object};

    let (temp, joined, exists, number) = with_object("Scripting.FileSystemObject", |fso| {
        Ok((
            fso.call("GetTempName", &[])?.to_text(),
            fso.call(
                "BuildPath",
                &[Variant::from(r"C:\jobs"), Variant::from("ü.prz")],
            )?
            .to_text(),
            fso.call("FolderExists", &[Variant::from(r"C:\Windows")])?
                .to_bool(),
            fso.call("GetDriveName", &[Variant::from(r"C:\jobs")])?
                .to_text(),
        ))
    })
    .unwrap();
    assert_eq!(
        Path::new(&temp).extension().and_then(|e| e.to_str()),
        Some("tmp"),
        "{temp}"
    );
    assert_eq!(
        joined, r"C:\jobs\ü.prz",
        "strings survive the BSTR round trip"
    );
    assert!(exists);
    assert_eq!(number, "C:");

    let missing = with_object("Scripting.FileSystemObject", |fso| {
        fso.call("GetFile", &[Variant::from(r"C:\no\such\file.prz")])
            .map(|v| v.to_text())
    });
    let missing = missing.unwrap_err();
    assert!(missing.is_failed_call(), "{missing}");
    assert!(missing.to_string().starts_with("GetFile: "), "{missing}");
    let unknown = with_object("Scripting.FileSystemObject", |fso| {
        fso.call("NoSuchMethod", &[]).map(|_| ())
    });
    let unknown = unknown.unwrap_err();
    assert!(unknown.is_failed_call(), "{unknown}");
}

#[cfg(windows)]
#[test]
fn variants_convert() {
    use cam_solidcam::dispatch::Variant;

    assert!(Variant::default().is_empty());
    assert_eq!(Variant::default().to_text(), "");
    assert!(Variant::from(true).to_bool());
    assert!(!Variant::from(false).to_bool());
    assert_eq!(Variant::from(42).to_text(), "42");
    assert_eq!(Variant::from(-2).to_i32(), Some(-2));
    assert_eq!(Variant::from("3").to_i32(), Some(3));
    assert_eq!(Variant::default().to_i32(), None);
    assert!(Variant::from(1).to_bool());
    assert_eq!(Variant::from("κείμενο").to_text(), "κείμενο");
    assert!(!Variant::from("not a bool").to_bool());
}
