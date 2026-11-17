Label: captured. Image: deepin/deepin-core at deepin/deepin-core@sha256:6bc93d870a071c0937b89fff13757b8fdcc34c4841372945253ee1f034e45754.
Date captured: 2026-11-17. Run on the build VM with docker, files copied byte for byte, sha256 checked on both sides.
Note: the image is in the deepin namespace on Docker Hub. It is Deepin Server 15; the os-release has no ID_LIKE, so the family comes from the ID.
Package manager files: empty executables placed where `command -v` printed the command in this image (run read only, the list of commands is in the fixtures README). Nothing else was run in the image.
