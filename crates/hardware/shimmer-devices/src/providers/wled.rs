//! WLED lights over its UDP realtime protocol (DNRGB), `docs/hardware/wled.md`. Volatile: WLED
//! returns to its own lighting `TIMEOUT_S` seconds after the last packet.

/// WLED's default realtime UDP port.
pub const PORT: u16 = 21324;
/// LEDs one DNRGB packet carries.
pub const PER_PACKET: usize = 489;
/// Most LEDs streamed to one device.
pub const MAX_LEDS: usize = 1500;
/// Seconds WLED keeps the colours after the last packet.
pub const TIMEOUT_S: u8 = 2;
/// Bytes of the largest packet.
pub const PACKET: usize = 4 + PER_PACKET * 3;
const DNRGB: u8 = 4;

/// Builds the packets for `leds` (at most `MAX_LEDS`) in `buf`, handing each to `send`.
pub fn send_frame<E>(
    leds: &[[u8; 3]],
    buf: &mut [u8; PACKET],
    mut send: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    for (i, chunk) in leds[..leds.len().min(MAX_LEDS)]
        .chunks(PER_PACKET)
        .enumerate()
    {
        let [hi, lo] = ((i * PER_PACKET) as u16).to_be_bytes();
        buf[..4].copy_from_slice(&[DNRGB, TIMEOUT_S, hi, lo]);
        for (b, rgb) in buf[4..].chunks_exact_mut(3).zip(chunk) {
            b.copy_from_slice(rgb);
        }
        send(&buf[..4 + chunk.len() * 3])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packets(leds: &[[u8; 3]]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        send_frame::<()>(leds, &mut [0; PACKET], |p| {
            out.push(p.to_vec());
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn a_frame_is_dnrgb_packets_of_489_leds_with_their_start_index() {
        assert_eq!(
            packets(&[[1, 2, 3], [4, 5, 6]]),
            vec![vec![4, 2, 0, 0, 1, 2, 3, 4, 5, 6]]
        );
        let long = packets(&[[9; 3]; 490]);
        assert_eq!(long.len(), 2);
        assert_eq!(long[0].len(), PACKET);
        assert_eq!(
            long[1],
            vec![4, 2, 0x01, 0xE9, 9, 9, 9],
            "the 490th LED starts at index 489"
        );
        assert_eq!(
            packets(&[[0; 3]; 2000])
                .iter()
                .map(|p| (p.len() - 4) / 3)
                .sum::<usize>(),
            MAX_LEDS
        );
        assert!(packets(&[]).is_empty());
    }
}
