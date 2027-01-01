# Windows Dynamic Lighting (lamp arrays through Windows)

Shimmer RGB lights every HID LampArray device Windows 11 lists through the `Windows.Devices.Lights`
interface, except the devices it drives directly: Gigabyte RGB Fusion 2 controllers, whose Dynamic
Lighting mode it turns off (`gigabyte-fusion2-usb.md`), and ASUS laptop keyboards
(`asus-laptops.md`). While OpenRGB or an app on the conflict list runs, Shimmer RGB turns the arrays
dark and lets go of them.

## Who may light the arrays

Windows lets one app light an array at a time: the app in the foreground, or a background program
that has package identity, declares itself a lighting app and comes first under Background light
control in Settings, Personalization, Dynamic Lighting. `rgbd.exe` has no window, so it needs
package identity. The dot beside "Windows Dynamic Lighting" on the Devices page is steady when
Windows lets Shimmer RGB light the arrays and pulses when it does not.

Package identity is opt-in and needs the Windows SDK:

1. Build with `powershell -ExecutionPolicy Bypass -File tools\package.ps1 -Identity`. `rgbd.exe`
   then carries a manifest naming the package in `packaging\AppxManifest.xml`; the normal build
   carries none.
2. In a PowerShell run as administrator:
   `powershell -ExecutionPolicy Bypass -File tools\identity.ps1`. It packs the manifest into
   `dist\ShimmerRGB.msix`, signs it with a self-signed certificate made for this PC (trusted under
   the machine's Trusted People), and registers it with the program files left in
   `dist\Shimmer RGB`.
3. Start Shimmer RGB again and choose it under Background light control.

`tools\identity.ps1 -Remove` unregisters the package and deletes the certificate. The package
turns off file and registry redirection, so `rgbd.exe` keeps using `%APPDATA%\Shimmer RGB`.

## What is sent

| Call | Storage |
|---|---|
| List lamp arrays, open one by id, read its vendor and product ids, lamp count, lamp positions, bounding box, shortest update interval and availability | Read only |
| Set the colours of every lamp by index | Shown until the next colours; nothing is saved on the device |

Colours are sent only when they change, and no sooner after the last update than the array's
shortest update interval. When lighting stops every array gets black. Shimmer RGB looks for added or
removed arrays every 10 s and asks every second whether Windows lets it light them.

## Outputs

Each array is an output (numbers 44 to 59), keyed by its vendor and product ids in hex (`VVVV:PPPP`,
a second of the same product `VVVV:PPPP #2`). Its lamps are placed where the array reports them, in
mm from the centre of its bounding box; an array with an empty box becomes a strip.

## Tier

Normal (`../safety.md` rule 13): colours through Windows' own API only.
