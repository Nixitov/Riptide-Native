use std::error::Error;

use riptide_pe::ImageInfo;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let (Some(path), Some(rva), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: pdata <image> <rva>".into());
    };
    let rva = rva.to_str().ok_or("RVA must be a number")?;
    let rva = match rva.strip_prefix("0x").or_else(|| rva.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16)?,
        None => rva.parse()?,
    };
    let image = ImageInfo::parse(&std::fs::read(path)?)?;
    if let Some(range) = image.range_containing(rva) {
        println!(
            "{:#x}..{:#x} unwind={:#x}",
            range.begin, range.end, range.unwind
        );
    } else {
        println!("no function");
    }
    Ok(())
}
