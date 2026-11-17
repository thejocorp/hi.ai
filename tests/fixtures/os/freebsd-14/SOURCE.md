Labels: documented. root/etc/os-release is the text the FreeBSD rc script writes (see https://raw.githubusercontent.com/freebsd/freebsd-src/main/libexec/rc/rc.d/os-release), with example version values. Date 2026-11-17.
The rc script writes /var/run/os-release; /etc/os-release is a link to it.
Replace with a capture on a FreeBSD 14 install (see S123).
No package manager file: pkg is not in the fixture list, so package_manager stays null.
