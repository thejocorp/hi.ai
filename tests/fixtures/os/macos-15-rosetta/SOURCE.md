Labels: documented (values are examples in the documented format, not captured on a Mac). Date 2026-11-17.
Docs: https://developer.apple.com/documentation/apple-silicon/about-the-rosetta-translation-environment and https://developer.apple.com/documentation/apple-silicon/porting-your-macos-apps-to-apple-silicon (sysctl keys), sw_vers output as shown by the macOS man page.
Intel build of the app under Rosetta: arm64 hardware, sysctl.proc_translated is 1.
Replace with a capture from the macOS release runner (see S123).
Package manager file: root/opt/homebrew/bin/brew is an empty executable at Homebrew's documented prefix for Apple silicon. Source: https://docs.brew.sh/Installation (the page says the default prefix is /opt/homebrew for Apple Silicon).
