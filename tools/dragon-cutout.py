#!/usr/bin/env python3
"""Cut out the roaring pro dragon (web/dragon/head.webp) and flame jet (web/dragon/flame-big.webp) cleanly.

Strips the surrounding background binary rain and rectangular haze from art/dragon/fire.jpg and art/dragon/flame.jpg
while preserving the dragon's solid body, glowing contour, open wing gaps, and warm binary fire.
"""
import pathlib
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

ROOT = pathlib.Path(__file__).resolve().parent.parent


def cutout_head(src_path, dst_path):
    """Segment the dragon head, neck, and wings cleanly from background binary rain."""
    arr = np.array(Image.open(src_path).convert("RGB"), dtype=np.float32)
    h, _w, _ = arr.shape
    mx = arr.max(axis=2)
    redness = arr[:, :, 0] - arr[:, :, 2]

    # Drop thin 1-3 px background rain columns while keeping thick glowing dragon rims and scales.
    raw_bright = (mx >= 108) | ((arr[:, :, 0] >= 75) & (redness >= 22))
    thick = ndimage.binary_opening(raw_bright, structure=np.ones((4, 4)))
    clean_bright = (ndimage.binary_dilation(thick, structure=np.ones((9, 9))) & (mx >= 92)) | (
        (arr[:, :, 0] >= 70) & (redness >= 22)
    )

    closed = ndimage.binary_closing(clean_bright, structure=np.ones((3, 3)))
    lbl, count = ndimage.label(closed)
    sizes = np.bincount(lbl.ravel())
    sizes[0] = 0
    main_id = int(np.argmax(sizes))
    main_skel = lbl == main_id

    # Keep large internal wing-digit ribs near the dragon skeleton without pulling in distant rain.
    dist_main = ndimage.distance_transform_edt(~main_skel)
    dragon_fg = main_skel.copy()
    for idx in range(1, count + 1):
        if idx != main_id and sizes[idx] >= 4000:
            comp = lbl == idx
            if dist_main[comp].min() < 45:
                dragon_fg |= comp

    # Keep enclosed head/jaw/neck cavities solid while leaving open wing-to-body gaps transparent.
    enclosed_body = ndimage.binary_fill_holes(ndimage.binary_closing(main_skel, structure=np.ones((9, 9))))
    dist_fg = ndimage.distance_transform_edt(~dragon_fg)
    outer_halo = np.clip(1.0 - dist_fg / 10.0, 0.0, 1.0) ** 1.6
    unscreen_a = np.clip((mx - 18.0) / 218.0, 0.0, 1.0)
    dist_body_in = ndimage.distance_transform_edt(enclosed_body)
    glow_alpha = np.clip(unscreen_a * 1.45, 0.0, 1.0) * outer_halo
    alpha = np.where(enclosed_body, np.maximum(glow_alpha, np.clip(dist_body_in / 2.5, 0.0, 1.0)), glow_alpha)

    # Smooth dissolve along the bottom edge so lower neck and wing tips fade naturally.
    y_grid = np.linspace(0.0, 1.0, h)[:, None]
    alpha *= np.clip((0.96 - y_grid) / 0.10, 0.0, 1.0) ** 1.25

    safe_mx = np.maximum(mx, 1.0)
    unscreen_rgb = np.clip(arr * (255.0 / safe_mx[:, :, None]), 0.0, 255.0)
    solid_w = np.clip(dist_body_in / 2.5, 0.0, 1.0)[:, :, None]
    rgb_out = arr * solid_w + unscreen_rgb * (1.0 - solid_w)

    rgba = np.dstack([rgb_out, np.clip(alpha * 255.0, 0.0, 255.0)]).astype(np.uint8)
    out_im = Image.fromarray(rgba, "RGBA").resize((1100, 821), Image.Resampling.LANCZOS)
    out_im.save(dst_path, "WEBP", quality=88, method=6)


def cutout_flame(src_path, dst_path):
    """Keep only warm fire tongues and sparks, dropping cool cyan background binary columns."""
    arr = np.array(Image.open(src_path).convert("RGB"), dtype=np.float32)
    mx = arr.max(axis=2)
    warm = arr[:, :, 0] - arr[:, :, 2]
    lum = 0.299 * arr[:, :, 0] + 0.587 * arr[:, :, 1] + 0.114 * arr[:, :, 2]

    warm_mask = np.clip((warm - 12.0) / 48.0, 0.0, 1.0)
    hot_core = np.clip((lum - 180.0) / 60.0, 0.0, 1.0)
    fire_keep = np.maximum(warm_mask, hot_core)

    core_fg = (warm >= 40) & (mx >= 70)
    core_fg = ndimage.binary_dilation(
        ndimage.binary_opening(core_fg, structure=np.ones((3, 3))),
        structure=np.ones((45, 45)),
    )
    fire_keep *= np.where(core_fg, 1.0, 0.0)
    alpha = np.clip((mx - 14.0) / 225.0, 0.0, 1.0) * fire_keep

    safe_mx = np.maximum(mx, 1.0)
    rgb = np.clip(arr * (255.0 / safe_mx[:, :, None]), 0.0, 255.0)
    rgba = np.dstack([rgb, np.clip(alpha * 255.0, 0.0, 255.0)]).astype(np.uint8)
    out_im = (
        Image.fromarray(rgba, "RGBA")
        .transpose(Image.Transpose.FLIP_LEFT_RIGHT)
        .resize((900, 651), Image.Resampling.LANCZOS)
    )
    out_im.save(dst_path, "WEBP", quality=85, method=6)


def main():
    cutout_head(ROOT / "art" / "dragon" / "fire.jpg", ROOT / "web" / "dragon" / "head.webp")
    cutout_flame(ROOT / "art" / "dragon" / "flame.jpg", ROOT / "web" / "dragon" / "flame-big.webp")


if __name__ == "__main__":
    sys.exit(main())
