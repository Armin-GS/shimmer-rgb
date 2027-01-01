//! Lists the HID interfaces of one vendor ID. Opens nothing. Usage: `hid_list <vid hex>`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let vid = u16::from_str_radix(
        &std::env::args().nth(1).ok_or("give a vendor ID in hex")?,
        16,
    )?;
    let api = hidapi::HidApi::new()?;
    for d in api.device_list().filter(|d| d.vendor_id() == vid) {
        println!(
            "{:04X}:{:04X} interface {} usage page {:04X} usage {:04X}",
            d.vendor_id(),
            d.product_id(),
            d.interface_number(),
            d.usage_page(),
            d.usage()
        );
    }
    Ok(())
}
