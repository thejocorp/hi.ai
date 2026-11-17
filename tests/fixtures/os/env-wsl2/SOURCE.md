Labels: root/etc/os-release is copied from the captured ubuntu-24.04 case (same bytes). The WSL2 kernel lines are documented: the marker form from https://learn.microsoft.com/en-us/windows/wsl/wsl2-kernel. The kernel number is an example.
Date 2026-11-17. WSL_DISTRO_NAME is an environment variable, not a file: it is not in this folder.
Replace with a capture inside a WSL2 distro on a Windows runner (see S123).
Package manager file: an assumption, not captured. The file at the system's usual default manager path is placed as an empty executable so the rule can be tested.
