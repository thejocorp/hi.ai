Labels: documented (values are examples in the documented format, not captured on a Mac). Date 2026-11-17.
Docs: https://developer.apple.com/documentation/apple-silicon/about-the-rosetta-translation-environment and https://developer.apple.com/documentation/apple-silicon/porting-your-macos-apps-to-apple-silicon (sysctl keys), sw_vers output as shown by the macOS man page.
Intel Mac: hw.optional.arm64 and sysctl.proc_translated are absent, so the files are empty.
Replace with a capture from the macOS release runner (see S123).
No package manager file: a fresh Mac has no Homebrew. The Intel prefix is not stated on https://docs.brew.sh/Installation, so none is placed.
