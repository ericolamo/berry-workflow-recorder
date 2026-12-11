#!/usr/bin/env python3
"""Draw the app and tray icons. Local only: no downloads.

The app icon is painted at 1024px from assets/berry-logo.png, then scaled
down for the PNG, ICO, and ICNS files. Tray icons are the same dots as before.
"""

import math
import struct
import zlib
from array import array
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ICONS = ROOT / "src-tauri" / "icons"
LOGO = ROOT / "assets" / "berry-logo.png"

# Berry navy tile. Same 6% margin and 22% corner radius as the previous tile.
NAVY = (0x10, 0x22, 0x3F, 255)
TILE_MARGIN = 0.06
TILE_RADIUS = 0.22

# Viewfinder brackets: outer corners at 18% and 82%, arms 14% long, 4% thick.
BRACKET_CORNER = 0.18
BRACKET_FAR = 0.82
BRACKET_LENGTH = 0.14
BRACKET_THICKNESS = 0.04

# The logo file is 200x200 RGB on white. The ball fills pixels 26 through 175
# inclusive, so the circle runs from edge 26 to edge 176.
LOGO_CX = 101.0
LOGO_CY = 101.0
LOGO_RADIUS = 75.0
LOGO_DIAMETER = 150.0
LOGO_SCALE = 0.44

MASTER = 1024


def chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def png(width: int, height: int, pixels) -> bytes:
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(pixels[y])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def png_flat(width: int, height: int, flat: bytearray) -> bytes:
    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)
        raw.extend(flat[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def coverage(cx, cy, radius, x, y) -> float:
    inside = 0
    for sy in (0.2, 0.5, 0.8):
        for sx in (0.2, 0.5, 0.8):
            dx = x + sx - cx
            dy = y + sy - cy
            if dx * dx + dy * dy <= radius * radius:
                inside += 1
    return inside / 9


def blend(dst, src, alpha):
    if alpha <= 0:
        return dst
    if alpha >= 1:
        return src
    return tuple(int(dst[i] * (1 - alpha) + src[i] * alpha) for i in range(4))


def circle_icon(size: int, fill, stroke) -> bytes:
    pixels = []
    cx = cy = size / 2
    outer = size * 0.46
    inner = size * 0.34
    for y in range(size):
        row = bytearray()
        for x in range(size):
            outer_a = coverage(cx, cy, outer, x, y)
            inner_a = coverage(cx, cy, inner, x, y)
            color = (0, 0, 0, 0)
            color = blend(color, stroke, outer_a)
            color = blend(color, fill, inner_a)
            row.extend(int(c) for c in color)
        pixels.append(row)
    return png(size, size, pixels)


def read_png(path: Path):
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path} is not a PNG")
    pos = 8
    width = height = color = None
    idat = b""
    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        tag = data[pos + 4 : pos + 8]
        chunk_data = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            width, height, bit, color = struct.unpack(">IIBB", chunk_data[:10])
            if bit != 8 or color not in (2, 6) or chunk_data[10] != 0:
                raise SystemExit(f"{path} must be 8-bit RGB or RGBA without interlacing")
        elif tag == b"IDAT":
            idat += chunk_data
        elif tag == b"IEND":
            break
    if width is None:
        raise SystemExit(f"{path} is missing IHDR")
    bpp = 3 if color == 2 else 4
    raw = zlib.decompress(idat)
    rows = []
    index = 0
    stride = width * bpp
    prev = bytearray(stride)
    for _y in range(height):
        filt = raw[index]
        index += 1
        row = bytearray(raw[index : index + stride])
        index += stride
        if filt == 1:
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                row[x] = (row[x] + left) & 255
        elif filt == 2:
            for x in range(stride):
                row[x] = (row[x] + prev[x]) & 255
        elif filt == 3:
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                row[x] = (row[x] + ((left + prev[x]) // 2)) & 255
        elif filt == 4:
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev[x]
                ul = prev[x - bpp] if x >= bpp else 0
                row[x] = (row[x] + _paeth(left, up, ul)) & 255
        elif filt != 0:
            raise SystemExit(f"unsupported PNG filter {filt}")
        prev = row
        rows.append(row)
    return width, height, bpp, rows


def _paeth(left: int, up: int, ul: int) -> int:
    estimate = left + up - ul
    dl = abs(estimate - left)
    du = abs(estimate - up)
    dul = abs(estimate - ul)
    if dl <= du and dl <= dul:
        return left
    if du <= dul:
        return up
    return ul


def masked_logo():
    """Crop the ball to its circle and drop the white background.

    Edge pixels are unblended against white so the navy tile does not show a
    pale fringe. The highlight and star sit inside the circle and stay.
    """
    width, height, bpp, rows = read_png(LOGO)
    if (width, height, bpp) != (200, 200, 3):
        raise SystemExit(f"{LOGO} must be a 200x200 RGB PNG")
    # Straight RGBA, row-major. Alpha is 0..1 coverage of the circle.
    red = array("f", [0.0]) * (width * height)
    green = array("f", [0.0]) * (width * height)
    blue = array("f", [0.0]) * (width * height)
    alpha = array("f", [0.0]) * (width * height)
    samples = (0.125, 0.375, 0.625, 0.875)
    rim_white = 0
    for y in range(height):
        row = rows[y]
        for x in range(width):
            inside = 0
            for sy in samples:
                for sx in samples:
                    dx = x + sx - LOGO_CX
                    dy = y + sy - LOGO_CY
                    if dx * dx + dy * dy <= LOGO_RADIUS * LOGO_RADIUS:
                        inside += 1
            cover = inside / 16
            if cover <= 0:
                continue
            offset = x * 3
            sr = row[offset]
            sg = row[offset + 1]
            sb = row[offset + 2]
            if cover < 1:
                # The file was drawn on white. Remove that background from the rim.
                keep = cover
                sr = (sr - 255 * (1 - keep)) / keep
                sg = (sg - 255 * (1 - keep)) / keep
                sb = (sb - 255 * (1 - keep)) / keep
                sr = 0 if sr < 0 else 255 if sr > 255 else sr
                sg = 0 if sg < 0 else 255 if sg > 255 else sg
                sb = 0 if sb < 0 else 255 if sb > 255 else sb
            index = y * width + x
            red[index] = sr / 255
            green[index] = sg / 255
            blue[index] = sb / 255
            alpha[index] = cover
            # A near-white rim pixel would show as a halo on the navy tile.
            if cover < 0.98 and sr > 240 and sg > 240 and sb > 240:
                rim_white += 1
    if rim_white:
        raise SystemExit(f"logo mask left {rim_white} white rim pixels")
    return width, height, red, green, blue, alpha


def sample_logo(logo, x: float, y: float):
    width, height, red, green, blue, alpha = logo
    if x < 0 or y < 0 or x >= width - 1 or y >= height - 1:
        return 0.0, 0.0, 0.0, 0.0
    x0 = int(x)
    y0 = int(y)
    fx = x - x0
    fy = y - y0
    ix = 1 - fx
    iy = 1 - fy
    weights = (ix * iy, fx * iy, ix * fy, fx * fy)
    indexes = (y0 * width + x0, y0 * width + x0 + 1, (y0 + 1) * width + x0, (y0 + 1) * width + x0 + 1)
    r = g = b = a = 0.0
    for weight, index in zip(weights, indexes):
        pa = alpha[index]
        if pa == 0 or weight == 0:
            continue
        r += red[index] * pa * weight
        g += green[index] * pa * weight
        b += blue[index] * pa * weight
        a += pa * weight
    if a <= 0:
        return 0.0, 0.0, 0.0, 0.0
    return r / a, g / a, b / a, a


def _dist_segment(px, py, x0, y0, x1, y1) -> float:
    dx = x1 - x0
    dy = y1 - y0
    length = dx * dx + dy * dy
    if length == 0:
        return math.hypot(px - x0, py - y0)
    t = ((px - x0) * dx + (py - y0) * dy) / length
    if t < 0:
        t = 0.0
    elif t > 1:
        t = 1.0
    return math.hypot(px - (x0 + t * dx), py - (y0 + t * dy))


def bracket_coverage(px: float, py: float, ox: float, oy: float, sx: float, sy: float, length: float, thick: float) -> float:
    """One L bracket. sx/sy are +1 or -1, the direction each arm leaves the corner.

    The stroke uses round caps and a round outer corner, so the elbow and the
    arm tips are semicircles of the stroke thickness.
    """
    radius = thick * 0.5
    lx = (px - ox) * sx
    ly = (py - oy) * sy
    # Reject pixels well outside this bracket before measuring the stroke.
    if lx < -1 or ly < -1 or lx > length + 1 or ly > length + 1:
        return 0.0
    horizontal = _dist_segment(lx, ly, radius, radius, length - radius, radius)
    vertical = _dist_segment(lx, ly, radius, radius, radius, length - radius)
    dist = horizontal if horizontal < vertical else vertical
    dist -= radius
    cover = 0.5 - dist
    if cover <= 0:
        return 0.0
    if cover >= 1:
        return 1.0
    return cover


def render_master(logo) -> bytearray:
    size = MASTER
    buf = bytearray(size * size * 4)
    margin = size * TILE_MARGIN
    radius = size * TILE_RADIUS
    left = margin
    right = size - margin
    top = margin
    bottom = size - margin
    inner = radius
    navy_r, navy_g, navy_b = NAVY[0], NAVY[1], NAVY[2]
    for y in range(size):
        py = y + 0.5
        row = y * size * 4
        cy = py
        if cy < top + inner:
            cy = top + inner
        elif cy > bottom - inner:
            cy = bottom - inner
        for x in range(size):
            px = x + 0.5
            cx = px
            if cx < left + inner:
                cx = left + inner
            elif cx > right - inner:
                cx = right - inner
            dist = math.hypot(px - cx, py - cy) - radius
            cover = 0.5 - dist
            if cover <= 0:
                continue
            if cover > 1:
                cover = 1.0
            index = row + x * 4
            buf[index] = navy_r
            buf[index + 1] = navy_g
            buf[index + 2] = navy_b
            buf[index + 3] = int(cover * 255 + 0.5)

    length = size * BRACKET_LENGTH
    thick = size * BRACKET_THICKNESS
    near = size * BRACKET_CORNER
    far = size * BRACKET_FAR
    corners = (
        (near, near, 1.0, 1.0),
        (far, near, -1.0, 1.0),
        (near, far, 1.0, -1.0),
        (far, far, -1.0, -1.0),
    )
    pad = 2
    reach = int(length) + pad
    for ox, oy, sx, sy in corners:
        x_start = int(ox - (reach if sx < 0 else pad))
        x_end = int(ox + (reach if sx > 0 else pad))
        y_start = int(oy - (reach if sy < 0 else pad))
        y_end = int(oy + (reach if sy > 0 else pad))
        if x_start < 0:
            x_start = 0
        if y_start < 0:
            y_start = 0
        if x_end > size - 1:
            x_end = size - 1
        if y_end > size - 1:
            y_end = size - 1
        for y in range(y_start, y_end + 1):
            row = y * size * 4
            py = y + 0.5
            for x in range(x_start, x_end + 1):
                cover = bracket_coverage(x + 0.5, py, ox, oy, sx, sy, length, thick)
                if cover <= 0:
                    continue
                index = row + x * 4
                _over(buf, index, 255, 255, 255, cover)

    logo_px = size * LOGO_SCALE
    scale = logo_px / LOGO_DIAMETER
    half = logo_px / 2 + 2
    x0 = int(size / 2 - half)
    x1 = int(size / 2 + half)
    y0 = int(size / 2 - half)
    y1 = int(size / 2 + half)
    if x0 < 0:
        x0 = 0
    if y0 < 0:
        y0 = 0
    if x1 > size - 1:
        x1 = size - 1
    if y1 > size - 1:
        y1 = size - 1
    center = size / 2
    for y in range(y0, y1 + 1):
        row = y * size * 4
        py = y + 0.5
        src_y = LOGO_CY + (py - center) / scale - 0.5
        for x in range(x0, x1 + 1):
            src_x = LOGO_CX + ((x + 0.5) - center) / scale - 0.5
            red, green, blue, cover = sample_logo(logo, src_x, src_y)
            if cover <= 0:
                continue
            index = row + x * 4
            _over(buf, index, int(red * 255 + 0.5), int(green * 255 + 0.5), int(blue * 255 + 0.5), cover)
    return buf


def _over(buf: bytearray, index: int, sr: int, sg: int, sb: int, sa: float) -> None:
    da = buf[index + 3]
    if sa >= 1 and da == 255:
        buf[index] = sr
        buf[index + 1] = sg
        buf[index + 2] = sb
        return
    da_f = da / 255
    out_a = sa + da_f * (1 - sa)
    if out_a <= 0:
        return
    inv = 1 / out_a
    keep = da_f * (1 - sa)
    buf[index] = int((sr / 255 * sa + buf[index] / 255 * keep) * inv * 255 + 0.5)
    buf[index + 1] = int((sg / 255 * sa + buf[index + 1] / 255 * keep) * inv * 255 + 0.5)
    buf[index + 2] = int((sb / 255 * sa + buf[index + 2] / 255 * keep) * inv * 255 + 0.5)
    buf[index + 3] = int(out_a * 255 + 0.5)


def _srgb_tables():
    to_linear = array("d")
    for value in range(256):
        channel = value / 255
        if channel <= 0.04045:
            to_linear.append(channel / 12.92)
        else:
            to_linear.append(((channel + 0.055) / 1.055) ** 2.4)
    return to_linear


def downsample(master: bytearray, size: int) -> bytes:
    if size == MASTER:
        return png_flat(MASTER, MASTER, master)
    if MASTER % size != 0:
        raise SystemExit(f"{MASTER} does not divide into {size}")
    factor = MASTER // size
    area = factor * factor
    to_linear = _srgb_tables()
    rows = []
    for y in range(size):
        row = bytearray()
        y0 = y * factor
        for x in range(size):
            x0 = x * factor
            lr = lg = lb = la = 0.0
            for yy in range(y0, y0 + factor):
                base = (yy * MASTER + x0) * 4
                for xx in range(factor):
                    index = base + xx * 4
                    cover = master[index + 3] / 255
                    if cover == 0:
                        continue
                    lr += to_linear[master[index]] * cover
                    lg += to_linear[master[index + 1]] * cover
                    lb += to_linear[master[index + 2]] * cover
                    la += cover
            if la == 0:
                row.extend((0, 0, 0, 0))
                continue
            inv = 1 / la
            row.append(_from_linear(lr * inv))
            row.append(_from_linear(lg * inv))
            row.append(_from_linear(lb * inv))
            row.append(int(la / area * 255 + 0.5))
        rows.append(row)
    return png(size, size, rows)


def _from_linear(channel: float) -> int:
    if channel <= 0.0031308:
        encoded = 12.92 * channel
    else:
        encoded = 1.055 * (channel ** (1 / 2.4)) - 0.055
    value = int(encoded * 255 + 0.5)
    if value < 0:
        return 0
    if value > 255:
        return 255
    return value


def ico(images: list[tuple[int, bytes]]) -> bytes:
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries = b""
    blob = b""
    for size, data in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        blob += data
    return header + entries + blob


def icns(entries: list[tuple[bytes, bytes]]) -> bytes:
    body = b""
    for kind, data in entries:
        body += kind + struct.pack(">I", 8 + len(data)) + data
    return b"icns" + struct.pack(">I", 8 + len(body)) + body


def main() -> None:
    ICONS.mkdir(parents=True, exist_ok=True)
    stroke = (40, 44, 51, 255)
    (ICONS / "tray-idle.png").write_bytes(circle_icon(44, (232, 234, 237, 255), stroke))
    (ICONS / "tray-recording.png").write_bytes(circle_icon(44, (226, 59, 47, 255), stroke))
    (ICONS / "tray-paused.png").write_bytes(circle_icon(44, (245, 181, 24, 255), stroke))

    logo = masked_logo()
    master = render_master(logo)
    written = {
        32: "32x32.png",
        128: "128x128.png",
        256: "128x128@2x.png",
        512: "icon.png",
    }
    encoded = {}
    for size in (16, 32, 64, 128, 256, 512, 1024):
        encoded[size] = downsample(master, size)
        name = written.get(size)
        if name:
            (ICONS / name).write_bytes(encoded[size])
    (ICONS / "icon.ico").write_bytes(ico([(size, encoded[size]) for size in (16, 32, 64, 128, 256)]))
    (ICONS / "icon.icns").write_bytes(
        icns(
            [
                (b"icp4", encoded[16]),
                (b"icp5", encoded[32]),
                (b"icp6", encoded[64]),
                (b"ic07", encoded[128]),
                (b"ic08", encoded[256]),
                (b"ic09", encoded[512]),
                (b"ic10", encoded[1024]),
            ]
        )
    )
    print(f"wrote icons in {ICONS}")


if __name__ == "__main__":
    main()
