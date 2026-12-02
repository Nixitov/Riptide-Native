//! Opt-in parse of the user-supplied title image.
//!
//! Set `RIPTIDE_TITLE_EXE` to the title path and run
//! `cargo test -p riptide-pe --test title -- --ignored`. This test parses only;
//! it does not map, bind or launch anything.

use riptide_pe::ImageInfo;

#[test]
#[ignore = "requires a local copy of the title (RIPTIDE_TITLE_EXE)"]
fn parses_the_title_image_when_available() {
    let Some(path) = std::env::var_os("RIPTIDE_TITLE_EXE") else {
        eprintln!("skipped: set RIPTIDE_TITLE_EXE to run the title parse");
        return;
    };
    let bytes = std::fs::read(path).expect("read the title image");
    let image = ImageInfo::parse(&bytes).expect("parse the title image");

    assert_eq!(image.machine, 0x8664);
    assert_eq!(image.imports.len(), 68);
    assert_eq!(image.import_count(), 587);
    assert_eq!(image.delay_imports.len(), 0);
    assert_eq!(image.sections.len(), 10);
    assert!(image.rva_to_file_offset(image.entry_rva).is_some());
    assert!(
        image
            .tls
            .as_ref()
            .is_some_and(|tls| tls.callback_rvas.len() == 2)
    );
    assert!(
        image
            .exports
            .iter()
            .any(|export| export.name.as_deref() == Some("__XMemAllocationHooks__"))
    );
}
