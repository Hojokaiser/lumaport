# Text for the Microsoft Store

The Store wants needed programs named at the very start of the description (policy 10.2.4).

## Description

LumaPort needs another program: UxPlay (free, GPL). It is not part of LumaPort. If it is missing, LumaPort explains
what it is and downloads it only if you agree.

LumaPort: a wireless port for your screen. Shows your iPhone, iPad or Mac on this PC. Choose the PC's name under Control Center > Screen
Mirroring, and the picture opens in its own window. Copy-protected video, such as Netflix, can't be shown.

Compatible with AirPlay. AirPlay, iPhone, iPad and Mac are trademarks of Apple Inc. LumaPort is not affiliated with or
endorsed by Apple. Free software under the GNU GPL, version 3.

## Notes for certification

- runFullTrust: a desktop program that starts UxPlay as a separate process.
- Bonjour isn't needed: Windows' own discovery (dnsapi.dll) announces the PC.
- Video: Microsoft's own H.264 decoder. Cisco's OpenH264 is downloaded from Cisco only if that one doesn't work.
- UxPlay is downloaded after the user agrees, from github.com/mbologna/uxplay-windows, always the same file, checked by
  its SHA-256. It contains reverse-engineered code for Apple's FairPlay.
- To test it, an iPhone, iPad or Mac on the same network is needed.

## Links

- Privacy policy: https://github.com/Hojokaiser/lumaport/blob/main/PRIVACY.md
- Support: https://github.com/Hojokaiser/lumaport/issues
