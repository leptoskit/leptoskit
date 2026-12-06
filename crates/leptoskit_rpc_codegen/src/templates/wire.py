"""LKW v1 (LeptosKit Wire Format) zero-dependency binary columnar codec.

Media type: ``application/vnd.leptoskit.wire.v1``
Decodes all LKW v1 row and adaptive columnar codecs (Bool RLE/bitmap,
Varint/Bitpack/Delta/Delta-Bitpack/Dict integers, bit-exact Float XOR/Scaled/Dict,
String Raw/Const/Dict/Prefix, Rust ADTs, Structs with skip masks, DynValue)
plus pure-Python LZ4 and stdlib Raw Deflate (``zlib``).
"""

from __future__ import annotations

import struct
import zlib
from typing import Any, Literal, Mapping

WIRE_CONTENT_TYPE = "application/vnd.leptoskit.wire.v1"

WireTransport = Literal["json", "wire", "wire+raw", "wire+lz4", "wire+deflate"]


def wire_accept_header(transport: WireTransport) -> str:
    if transport == "wire":
        return WIRE_CONTENT_TYPE
    if transport == "wire+raw":
        return f"{WIRE_CONTENT_TYPE}; compress=none"
    if transport == "wire+lz4":
        return f"{WIRE_CONTENT_TYPE}; compress=lz4"
    if transport == "wire+deflate":
        return f"{WIRE_CONTENT_TYPE}; compress=deflate"
    return "application/json"


_MAGIC = 0x4C
_VERSION = 1
_FLAG_VERSION_MASK = 0x03
_FLAG_SELF_DESCRIBING = 0x04
_FLAG_COMP_MASK = 0x18
_FLAG_COMP_NONE = 0x00
_FLAG_COMP_LZ4 = 0x08
_FLAG_COMP_DEFLATE = 0x10
_FLAG_HAS_SCHEMA_HASH = 0x20
_FLAG_RESERVED_MASK = 0xC0

_T_UNIT = 0
_T_BOOL = 1
_T_U8 = 2
_T_U16 = 3
_T_U32 = 4
_T_U64 = 5
_T_U128 = 6
_T_I8 = 7
_T_I16 = 8
_T_I32 = 9
_T_I64 = 10
_T_I128 = 11
_T_F32 = 12
_T_F64 = 13
_T_CHAR = 14
_T_STR = 15
_T_BYTES = 16
_T_DYN = 17
_FIRST_COMPOUND = 18

_U64_MASK = 0xFFFFFFFFFFFFFFFF
_I64_SIGN = 1 << 63
_POW10 = (1.0, 10.0, 100.0, 1_000.0, 10_000.0, 100_000.0, 1_000_000.0)


def _as_u64(v: int) -> int:
    return v & _U64_MASK


def _as_i64(v: int) -> int:
    u = v & _U64_MASK
    return u - (1 << 64) if (u & _I64_SIGN) else u


def _f32_round(v: float) -> float:
    return struct.unpack("<f", struct.pack("<f", v))[0]


class _Reader:
    __slots__ = ("buf", "pos", "end")

    def __init__(self, buf: memoryview | bytes | bytearray) -> None:
        self.buf = memoryview(buf)
        self.pos = 0
        self.end = len(self.buf)

    def remaining(self) -> int:
        return self.end - self.pos

    def finish(self) -> None:
        if self.pos != self.end:
            raise ValueError(f"LKW trailing bytes: {self.end - self.pos}")

    def read_u8(self) -> int:
        if self.pos >= self.end:
            raise ValueError("LKW truncated")
        b = self.buf[self.pos]
        self.pos += 1
        return b

    def read_bool(self) -> bool:
        b = self.read_u8()
        if b == 0:
            return False
        if b == 1:
            return True
        raise ValueError(f"LKW invalid bool byte: {b}")

    def read_slice(self, length: int) -> memoryview:
        if length < 0 or self.pos + length > self.end:
            raise ValueError("LKW truncated")
        out = self.buf[self.pos : self.pos + length]
        self.pos += length
        return out

    def read_uvarint(self) -> int:
        result = 0
        shift = 0
        for i in range(10):
            b = self.read_u8()
            if i == 9 and b > 1:
                raise ValueError("LKW u64 varint overflow")
            result |= (b & 0x7F) << shift
            if not (b & 0x80):
                return result
            shift += 7
        raise ValueError("LKW invalid varint")

    def read_svarint(self) -> int:
        u = self.read_uvarint()
        return _as_i64((u >> 1) ^ -(u & 1))

    def read_uvarint128(self) -> int:
        result = 0
        shift = 0
        for i in range(19):
            b = self.read_u8()
            if i == 18 and b > 3:
                raise ValueError("LKW u128 varint overflow")
            result |= (b & 0x7F) << shift
            if not (b & 0x80):
                return result
            shift += 7
        raise ValueError("LKW invalid u128 varint")

    def read_svarint128(self) -> int:
        u = self.read_uvarint128()
        return (u >> 1) ^ -(u & 1)

    def read_f32(self) -> float:
        return struct.unpack("<f", self.read_slice(4))[0]

    def read_f64(self) -> float:
        return struct.unpack("<d", self.read_slice(8))[0]

    def read_str(self) -> str:
        length = self.read_uvarint()
        return bytes(self.read_slice(length)).decode("utf-8")


def lz4_decompress(data: bytes | memoryview, expected_len: int) -> bytes:
    """Pure-Python LZ4 raw block decompressor."""
    src = memoryview(data)
    n = len(src)
    out = bytearray(expected_len)
    ip = 0
    op = 0
    while ip < n:
        token = src[ip]
        ip += 1
        lit_len = token >> 4
        if lit_len == 15:
            while True:
                if ip >= n:
                    raise ValueError("LZ4 truncated literal length")
                b = src[ip]
                ip += 1
                lit_len += b
                if b != 255:
                    break
        if ip + lit_len > n or op + lit_len > expected_len:
            raise ValueError("LZ4 literal out of bounds")
        out[op : op + lit_len] = src[ip : ip + lit_len]
        ip += lit_len
        op += lit_len
        if ip == n:
            break
        if ip + 2 > n:
            raise ValueError("LZ4 truncated match offset")
        offset = src[ip] | (src[ip + 1] << 8)
        ip += 2
        if offset == 0 or offset > op:
            raise ValueError("LZ4 invalid match offset")
        match_len = (token & 0x0F) + 4
        if (token & 0x0F) == 15:
            while True:
                if ip >= n:
                    raise ValueError("LZ4 truncated match length")
                b = src[ip]
                ip += 1
                match_len += b
                if b != 255:
                    break
        if op + match_len > expected_len:
            raise ValueError("LZ4 match overrun")
        if offset >= match_len:
            out[op : op + match_len] = out[op - offset : op - offset + match_len]
            op += match_len
        else:
            for _ in range(match_len):
                out[op] = out[op - offset]
                op += 1
    if op != expected_len:
        raise ValueError(f"LZ4 decoded {op} bytes, expected {expected_len}")
    return bytes(out)


def lz4_compress(data: bytes) -> bytes:
    """Pure-Python LZ4 raw block compressor."""
    n = len(data)
    out = bytearray()

    def write_extra(rem: int) -> None:
        while rem >= 255:
            out.append(255)
            rem -= 255
        out.append(rem)

    if n < 13:
        out.append(min(n, 15) << 4)
        if n >= 15:
            write_extra(n - 15)
        out.extend(data)
        return bytes(out)

    table = [-1] * 4096
    anchor = 0
    pos = 0
    match_limit = n - 5
    mf_limit = n - 12
    while pos <= mf_limit:
        seq = data[pos] | (data[pos + 1] << 8) | (data[pos + 2] << 16) | (data[pos + 3] << 24)
        h = ((seq * 2654435761) & 0xFFFFFFFF) >> 20
        cand = table[h]
        table[h] = pos
        if cand >= 0 and pos - cand <= 65535 and data[cand : cand + 4] == data[pos : pos + 4]:
            match_len = 4
            while pos + match_len < match_limit and data[cand + match_len] == data[pos + match_len]:
                match_len += 1
            lit_len = pos - anchor
            m_extra = match_len - 4
            out.append((min(lit_len, 15) << 4) | min(m_extra, 15))
            if lit_len >= 15:
                write_extra(lit_len - 15)
            out.extend(data[anchor:pos])
            offset = pos - cand
            out.append(offset & 0xFF)
            out.append((offset >> 8) & 0xFF)
            if m_extra >= 15:
                write_extra(m_extra - 15)
            pos += match_len
            anchor = pos
        else:
            pos += 1
    last_lit = n - anchor
    out.append(min(last_lit, 15) << 4)
    if last_lit >= 15:
        write_extra(last_lit - 15)
    out.extend(data[anchor:])
    return bytes(out)


def _read_fields(r: _Reader) -> list[tuple[str, int, bool]]:
    count = r.read_uvarint()
    return [(r.read_str(), r.read_uvarint(), r.read_bool()) for _ in range(count)]


def _decode_schema_table(r: _Reader) -> list[tuple[Any, ...]]:
    count = r.read_uvarint()
    types: list[tuple[Any, ...]] = []
    for _ in range(count):
        tag = r.read_u8()
        if tag == 0x11:
            types.append(("fixed_bytes", r.read_uvarint()))
        elif tag == 0x12:
            types.append(("option", r.read_uvarint()))
        elif tag == 0x13:
            types.append(("seq", r.read_uvarint()))
        elif tag == 0x14:
            types.append(("fixed_array", r.read_uvarint(), r.read_uvarint()))
        elif tag == 0x15:
            n = r.read_uvarint()
            types.append(("tuple", [r.read_uvarint() for _ in range(n)]))
        elif tag == 0x16:
            types.append(("map", r.read_uvarint(), r.read_uvarint()))
        elif tag == 0x17:
            types.append(("struct", _read_fields(r)))
        elif tag == 0x18:
            vn = r.read_uvarint()
            variants = []
            for _ in range(vn):
                idx = r.read_uvarint()
                name = r.read_str()
                vk = r.read_u8()
                if vk == 0:
                    variants.append((idx, name, "unit", None))
                elif vk == 1:
                    variants.append((idx, name, "newtype", r.read_uvarint()))
                elif vk == 2:
                    en = r.read_uvarint()
                    variants.append((idx, name, "tuple", [r.read_uvarint() for _ in range(en)]))
                elif vk == 3:
                    variants.append((idx, name, "struct", _read_fields(r)))
                else:
                    raise ValueError(f"LKW invalid variant kind: {vk}")
            types.append(("enum", variants))
        else:
            raise ValueError(f"LKW invalid schema tag: {tag}")
    return types


def _read_framed(r: _Reader) -> tuple[int, _Reader]:
    codec = r.read_u8()
    byte_len = r.read_uvarint()
    return codec, _Reader(r.read_slice(byte_len))


def _unpack_bits(buf: memoryview, count: int, width: int) -> list[int]:
    if width > 64:
        raise ValueError(f"LKW invalid bit width: {width}")
    if width == 0:
        if len(buf) != 0:
            raise ValueError("LKW trailing bytes in 0-bit bitpack")
        return [0] * count
    expected = (count * width + 7) // 8
    if len(buf) != expected:
        raise ValueError(f"LKW bitpack length mismatch: {len(buf)} != {expected}")
    mask = (1 << width) - 1
    out: list[int] = [0] * count
    acc = 0
    bits = 0
    pos = 0
    for i in range(count):
        while bits < width:
            acc |= buf[pos] << bits
            pos += 1
            bits += 8
        out[i] = acc & mask
        acc >>= width
        bits -= width
    return out


def _decode_bool_col(r: _Reader, count: int) -> list[bool]:
    codec, p = _read_framed(r)
    if codec == 0:
        p.finish()
        return [False] * count
    if codec == 1:
        p.finish()
        return [True] * count
    if codec == 2:
        raw = p.read_slice((count + 7) // 8)
        p.finish()
        return [bool((raw[i >> 3] >> (i & 7)) & 1) for i in range(count)]
    if codec == 3:
        if count == 0:
            p.finish()
            return []
        cur = p.read_bool()
        out: list[bool] = []
        while p.remaining() > 0:
            run = p.read_uvarint()
            out.extend([cur] * run)
            cur = not cur
        if len(out) != count:
            raise ValueError("LKW invalid bool RLE length")
        return out
    raise ValueError(f"LKW unknown bool codec: {codec}")


def _decode_u8_col(r: _Reader, count: int) -> bytes:
    codec, p = _read_framed(r)
    if codec == 0:
        raw = bytes(p.read_slice(count))
        p.finish()
        return raw
    if codec == 1:
        v = p.read_u8()
        p.finish()
        return bytes([v]) * count
    if codec == 2:
        runs = p.read_uvarint()
        out = bytearray()
        for _ in range(runs):
            v = p.read_u8()
            run = p.read_uvarint()
            out.extend([v] * run)
        p.finish()
        if len(out) != count:
            raise ValueError("LKW invalid u8 RLE length")
        return bytes(out)
    raise ValueError(f"LKW unknown u8 codec: {codec}")


def _decode_u64_col(r: _Reader, count: int) -> list[int]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        out = [p.read_uvarint() for _ in range(count)]
        p.finish()
        return out
    if codec == 1:
        v = p.read_uvarint()
        p.finish()
        return [v] * count
    if codec == 2:
        runs = p.read_uvarint()
        out = []
        for _ in range(runs):
            v = p.read_uvarint()
            run = p.read_uvarint()
            out.extend([v] * run)
        p.finish()
        return out
    if codec == 3:
        base = p.read_uvarint()
        width = p.read_u8()
        offsets = _unpack_bits(p.buf[p.pos :], count, width)
        return [_as_u64(base + d) for d in offsets]
    if codec == 4:
        acc = p.read_uvarint()
        out = [acc]
        for _ in range(1, count):
            d = p.read_svarint()
            acc = _as_u64(acc + _as_u64(d))
            out.append(acc)
        p.finish()
        return out
    if codec == 5:
        acc = p.read_uvarint()
        min_delta = p.read_svarint()
        width = p.read_u8()
        deltas = _unpack_bits(p.buf[p.pos :], count - 1, width)
        out = [acc]
        for d in deltas:
            delta = _as_i64(min_delta + _as_i64(d))
            acc = _as_u64(acc + _as_u64(delta))
            out.append(acc)
        return out
    if codec == 6:
        dict_len = p.read_uvarint()
        d = [p.read_uvarint() for _ in range(dict_len)]
        width = p.read_u8()
        indices = _unpack_bits(p.buf[p.pos :], count, width)
        return [d[i] for i in indices]
    raise ValueError(f"LKW unknown u64 codec: {codec}")


def _decode_i64_col(r: _Reader, count: int) -> list[int]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        out = [p.read_svarint() for _ in range(count)]
        p.finish()
        return out
    if codec == 1:
        v = p.read_svarint()
        p.finish()
        return [v] * count
    if codec == 2:
        runs = p.read_uvarint()
        out = []
        for _ in range(runs):
            v = p.read_svarint()
            run = p.read_uvarint()
            out.extend([v] * run)
        p.finish()
        return out
    if codec == 3:
        base = p.read_svarint()
        width = p.read_u8()
        offsets = _unpack_bits(p.buf[p.pos :], count, width)
        return [_as_i64(base + _as_i64(d)) for d in offsets]
    if codec == 4:
        acc = p.read_svarint()
        out = [acc]
        for _ in range(1, count):
            d = p.read_svarint()
            acc = _as_i64(acc + d)
            out.append(acc)
        p.finish()
        return out
    if codec == 5:
        acc = p.read_svarint()
        min_delta = p.read_svarint()
        width = p.read_u8()
        deltas = _unpack_bits(p.buf[p.pos :], count - 1, width)
        out = [acc]
        for d in deltas:
            delta = _as_i64(min_delta + _as_i64(d))
            acc = _as_i64(acc + delta)
            out.append(acc)
        return out
    if codec == 6:
        dict_len = p.read_uvarint()
        d = [p.read_svarint() for _ in range(dict_len)]
        width = p.read_u8()
        indices = _unpack_bits(p.buf[p.pos :], count, width)
        return [d[i] for i in indices]
    raise ValueError(f"LKW unknown i64 codec: {codec}")


def _decode_f32_col(r: _Reader, count: int) -> list[float]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        out = list(struct.unpack(f"<{count}f", p.read_slice(count * 4)))
        p.finish()
        return out
    if codec == 1:
        v = p.read_f32()
        p.finish()
        return [v] * count
    if codec == 2:
        runs = p.read_uvarint()
        out = []
        for _ in range(runs):
            v = p.read_f32()
            run = p.read_uvarint()
            out.extend([v] * run)
        p.finish()
        return out
    if codec == 3:
        prev = struct.unpack("<I", p.read_slice(4))[0]
        out = [struct.unpack("<f", struct.pack("<I", prev))[0]]
        for _ in range(1, count):
            mask = p.read_u8()
            x = 0
            for b in range(4):
                if (mask >> b) & 1:
                    x |= p.read_u8() << (b * 8)
            prev ^= x
            out.append(struct.unpack("<f", struct.pack("<I", prev))[0])
        p.finish()
        return out
    if codec == 4:
        dict_len = p.read_uvarint()
        d = [p.read_f32() for _ in range(dict_len)]
        width = p.read_u8()
        indices = _unpack_bits(p.buf[p.pos :], count, width)
        return [d[i] for i in indices]
    if codec == 5:
        scale = p.read_u8()
        factor = _f32_round(_POW10[scale])
        ints = _decode_i64_col(p, count)
        p.finish()
        return [_f32_round(_f32_round(float(i)) / factor) for i in ints]
    raise ValueError(f"LKW unknown f32 codec: {codec}")


def _decode_f64_col(r: _Reader, count: int) -> list[float]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        out = list(struct.unpack(f"<{count}d", p.read_slice(count * 8)))
        p.finish()
        return out
    if codec == 1:
        v = p.read_f64()
        p.finish()
        return [v] * count
    if codec == 2:
        runs = p.read_uvarint()
        out = []
        for _ in range(runs):
            v = p.read_f64()
            run = p.read_uvarint()
            out.extend([v] * run)
        p.finish()
        return out
    if codec == 3:
        prev = struct.unpack("<Q", p.read_slice(8))[0]
        out = [struct.unpack("<d", struct.pack("<Q", prev))[0]]
        for _ in range(1, count):
            mask = p.read_u8()
            x = 0
            for b in range(8):
                if (mask >> b) & 1:
                    x |= p.read_u8() << (b * 8)
            prev ^= x
            out.append(struct.unpack("<d", struct.pack("<Q", prev))[0])
        p.finish()
        return out
    if codec == 4:
        dict_len = p.read_uvarint()
        d = [p.read_f64() for _ in range(dict_len)]
        width = p.read_u8()
        indices = _unpack_bits(p.buf[p.pos :], count, width)
        return [d[i] for i in indices]
    if codec == 5:
        scale = p.read_u8()
        factor = _POW10[scale]
        ints = _decode_i64_col(p, count)
        p.finish()
        return [float(i) / factor for i in ints]
    raise ValueError(f"LKW unknown f64 codec: {codec}")


def _decode_str_col(r: _Reader, count: int) -> list[str]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        lens = _decode_u64_col(p, count)
        raw = bytes(p.buf[p.pos :])
        out: list[str] = []
        off = 0
        for l in lens:
            out.append(raw[off : off + l].decode("utf-8"))
            off += l
        if off != len(raw):
            raise ValueError("LKW trailing bytes in str RAW")
        return out
    if codec == 1:
        s = p.read_str()
        p.finish()
        return [s] * count
    if codec == 2:
        dict_len = p.read_uvarint()
        d = _decode_str_col(p, dict_len)
        indices = _decode_u64_col(p, count)
        p.finish()
        return [d[i] for i in indices]
    if codec == 3:
        shared = _decode_u64_col(p, count)
        suf_lens = _decode_u64_col(p, count)
        suf = bytes(p.buf[p.pos :])
        out = []
        prev = b""
        pos = 0
        for pre, slen in zip(shared, suf_lens):
            cur = prev[:pre] + suf[pos : pos + slen]
            pos += slen
            out.append(cur.decode("utf-8"))
            prev = cur
        if pos != len(suf):
            raise ValueError("LKW trailing bytes in str PREFIX")
        return out
    raise ValueError(f"LKW unknown str codec: {codec}")


def _decode_bytes_col(r: _Reader, count: int) -> list[list[int]]:
    codec, p = _read_framed(r)
    if count == 0:
        p.finish()
        return []
    if codec == 0:
        lens = _decode_u64_col(p, count)
        raw = p.buf[p.pos :]
        out = []
        off = 0
        for l in lens:
            out.append(list(raw[off : off + l]))
            off += l
        return out
    if codec == 1:
        b = list(p.read_slice(p.read_uvarint()))
        p.finish()
        return [list(b) for _ in range(count)]
    if codec == 2:
        dict_len = p.read_uvarint()
        d = _decode_bytes_col(p, dict_len)
        indices = _decode_u64_col(p, count)
        p.finish()
        return [list(d[i]) for i in indices]
    raise ValueError(f"LKW unknown bytes codec: {codec}")


def _decode_fixed_bytes_col(r: _Reader, width: int, count: int) -> list[list[int]]:
    codec, p = _read_framed(r)
    if count == 0 or width == 0:
        p.finish()
        return [[] for _ in range(count)]
    if codec == 0:
        raw = p.read_slice(count * width)
        p.finish()
        return [list(raw[i * width : (i + 1) * width]) for i in range(count)]
    if codec == 1:
        chunk = list(p.read_slice(width))
        p.finish()
        return [list(chunk) for _ in range(count)]
    if codec == 2:
        dict_len = p.read_uvarint()
        raw = p.read_slice(dict_len * width)
        indices = _decode_u64_col(p, count)
        p.finish()
        return [list(raw[i * width : (i + 1) * width]) for i in indices]
    raise ValueError(f"LKW unknown fixed_bytes codec: {codec}")


def _decode_dyn(r: _Reader) -> Any:
    tag = r.read_u8()
    if tag == 0x00:
        return None
    if tag == 0x01:
        return False
    if tag == 0x02:
        return True
    if tag == 0x03:
        return r.read_svarint()
    if tag == 0x04:
        return r.read_uvarint()
    if tag == 0x05:
        return r.read_f64()
    if tag == 0x06:
        return r.read_f32()
    if tag == 0x07:
        return r.read_str()
    if tag == 0x08:
        return list(r.read_slice(r.read_uvarint()))
    if tag == 0x09:
        return [_decode_dyn(r) for _ in range(r.read_uvarint())]
    if tag == 0x0A:
        return {str(_decode_dyn(r)): _decode_dyn(r) for _ in range(r.read_uvarint())}
    if tag == 0x0B:
        return r.read_svarint128()
    if tag == 0x0C:
        return r.read_uvarint128()
    if tag == 0x0D:
        return chr(r.read_uvarint())
    if tag == 0x0E:
        r.read_uvarint()
        name = r.read_str()
        payload = _decode_dyn(r)
        return name if payload is None else {name: payload}
    raise ValueError(f"LKW unknown dyn tag: {tag}")


def _option_inner(table: list[tuple[Any, ...]], ty: int) -> int | None:
    if ty < _FIRST_COMPOUND:
        return None
    td = table[ty - _FIRST_COMPOUND]
    return td[1] if td[0] == "option" else None


def _decode_struct_row(
    r: _Reader, table: list[tuple[Any, ...]], fields: list[tuple[str, int, bool]]
) -> dict[str, Any]:
    bit_count = 0
    for _, ty, has_skips in fields:
        if has_skips:
            bit_count += 1
        if ty == _T_BOOL or _option_inner(table, ty) is not None:
            bit_count += 1
    mask = r.read_slice((bit_count + 7) // 8) if bit_count > 0 else b""
    bit_idx = 0

    def next_bit() -> bool:
        nonlocal bit_idx
        v = bool((mask[bit_idx >> 3] >> (bit_idx & 7)) & 1)
        bit_idx += 1
        return v

    present: list[bool] = []
    flag_val: list[bool] = []
    for _, ty, has_skips in fields:
        present.append(next_bit() if has_skips else True)
        if ty == _T_BOOL or _option_inner(table, ty) is not None:
            flag_val.append(next_bit())
        else:
            flag_val.append(False)

    obj: dict[str, Any] = {}
    for i, (name, ty, _) in enumerate(fields):
        if not present[i]:
            continue
        if ty == _T_BOOL:
            obj[name] = flag_val[i]
        else:
            inner = _option_inner(table, ty)
            if inner is not None:
                obj[name] = _decode_row(r, table, inner) if flag_val[i] else None
            else:
                obj[name] = _decode_row(r, table, ty)
    return obj


def _decode_row(r: _Reader, table: list[tuple[Any, ...]], ty: int) -> Any:
    if ty == _T_UNIT:
        return None
    if ty == _T_BOOL:
        return r.read_bool()
    if ty == _T_U8:
        return r.read_u8()
    if ty == _T_I8:
        v = r.read_u8()
        return v - 256 if v >= 128 else v
    if ty in (_T_U16, _T_U32, _T_U64):
        return r.read_uvarint()
    if ty in (_T_I16, _T_I32, _T_I64):
        return r.read_svarint()
    if ty == _T_U128:
        return r.read_uvarint128()
    if ty == _T_I128:
        return r.read_svarint128()
    if ty == _T_F32:
        return r.read_f32()
    if ty == _T_F64:
        return r.read_f64()
    if ty == _T_CHAR:
        return chr(r.read_uvarint())
    if ty == _T_STR:
        return r.read_str()
    if ty == _T_BYTES:
        return list(r.read_slice(r.read_uvarint()))
    if ty == _T_DYN:
        return _decode_dyn(r)

    td = table[ty - _FIRST_COMPOUND]
    tag = td[0]
    if tag == "fixed_bytes":
        return list(r.read_slice(td[1]))
    if tag == "option":
        return _decode_row(r, table, td[1]) if r.read_bool() else None
    if tag == "seq":
        hdr = r.read_uvarint()
        if hdr == 0:
            return []
        length = hdr >> 1
        if hdr & 1:
            return _decode_column(r, table, td[1], length)
        return [_decode_row(r, table, td[1]) for _ in range(length)]
    if tag == "fixed_array":
        elem, length = td[1], td[2]
        if elem == _T_U8:
            return list(r.read_slice(length))
        if elem == _T_I8:
            return [b - 256 if b >= 128 else b for b in r.read_slice(length)]
        return [_decode_row(r, table, elem) for _ in range(length)]
    if tag == "tuple":
        return [_decode_row(r, table, e) for e in td[1]]
    if tag == "map":
        hdr = r.read_uvarint()
        if hdr == 0:
            return {}
        length = hdr >> 1
        if hdr & 1:
            keys = _decode_column(r, table, td[1], length)
            vals = _decode_column(r, table, td[2], length)
            return {str(k): v for k, v in zip(keys, vals)}
        return {str(_decode_row(r, table, td[1])): _decode_row(r, table, td[2]) for _ in range(length)}
    if tag == "struct":
        return _decode_struct_row(r, table, td[1])
    if tag == "enum":
        slot = r.read_uvarint()
        _, name, vk, payload = td[1][slot]
        if vk == "unit":
            return name
        if vk == "newtype":
            return {name: _decode_row(r, table, payload)}
        if vk == "tuple":
            return {name: [_decode_row(r, table, e) for e in payload]}
        return {name: _decode_struct_row(r, table, payload)}
    raise ValueError(f"LKW unknown TypeDef: {tag}")


def _decode_struct_column(
    r: _Reader,
    table: list[tuple[Any, ...]],
    fields: list[tuple[str, int, bool]],
    count: int,
) -> list[dict[str, Any]]:
    wire_fields = r.read_uvarint()
    rows: list[dict[str, Any]] = [{} for _ in range(count)]
    for fi in range(wire_fields):
        byte_len = r.read_uvarint()
        fcur = _Reader(r.read_slice(byte_len))
        if fi >= len(fields):
            continue
        name, ty, has_skips = fields[fi]
        if has_skips:
            pres = _decode_bool_col(fcur, count)
            pcnt = sum(1 for b in pres if b)
            vals = _decode_column(fcur, table, ty, pcnt) if pcnt > 0 else []
            vi = 0
            for i in range(count):
                if pres[i]:
                    rows[i][name] = vals[vi]
                    vi += 1
        else:
            vals = _decode_column(fcur, table, ty, count)
            for i in range(count):
                rows[i][name] = vals[i]
    return rows


def _decode_column(
    r: _Reader, table: list[tuple[Any, ...]], ty: int, count: int
) -> list[Any]:
    if count == 0:
        return []
    if ty == _T_UNIT:
        return [None] * count
    if ty == _T_BOOL:
        return _decode_bool_col(r, count)
    if ty == _T_U8:
        return list(_decode_u8_col(r, count))
    if ty == _T_I8:
        return [b - 256 if b >= 128 else b for b in _decode_u8_col(r, count)]
    if ty in (_T_U16, _T_U32, _T_U64):
        return _decode_u64_col(r, count)
    if ty in (_T_I16, _T_I32, _T_I64):
        return _decode_i64_col(r, count)
    if ty == _T_U128:
        codec, p = _read_framed(r)
        if codec == 1:
            v = p.read_uvarint128()
            p.finish()
            return [v] * count
        out = [p.read_uvarint128() for _ in range(count)]
        p.finish()
        return out
    if ty == _T_I128:
        codec, p = _read_framed(r)
        if codec == 1:
            v = p.read_svarint128()
            p.finish()
            return [v] * count
        out = [p.read_svarint128() for _ in range(count)]
        p.finish()
        return out
    if ty == _T_F32:
        return _decode_f32_col(r, count)
    if ty == _T_F64:
        return _decode_f64_col(r, count)
    if ty == _T_CHAR:
        return [chr(c) for c in _decode_u64_col(r, count)]
    if ty == _T_STR:
        return _decode_str_col(r, count)
    if ty == _T_BYTES:
        return _decode_bytes_col(r, count)
    if ty == _T_DYN:
        _, p = _read_framed(r)
        out = [_decode_dyn(p) for _ in range(count)]
        p.finish()
        return out

    td = table[ty - _FIRST_COMPOUND]
    tag = td[0]
    if tag == "fixed_bytes":
        return _decode_fixed_bytes_col(r, td[1], count)
    if tag == "option":
        pres = _decode_bool_col(r, count)
        some_cnt = sum(1 for b in pres if b)
        vals = _decode_column(r, table, td[1], some_cnt) if some_cnt > 0 else []
        out = []
        vi = 0
        for b in pres:
            if b:
                out.append(vals[vi])
                vi += 1
            else:
                out.append(None)
        return out
    if tag == "seq":
        lens = _decode_u64_col(r, count)
        total = sum(lens)
        flat = _decode_column(r, table, td[1], total) if total > 0 else []
        out = []
        pos = 0
        for l in lens:
            out.append(flat[pos : pos + l])
            pos += l
        return out
    if tag == "fixed_array":
        elem, length = td[1], td[2]
        flat = _decode_column(r, table, elem, count * length) if length > 0 else []
        return [flat[i * length : (i + 1) * length] for i in range(count)]
    if tag == "tuple":
        cols = [_decode_column(r, table, e, count) for e in td[1]]
        return [[c[i] for c in cols] for i in range(count)]
    if tag == "map":
        lens = _decode_u64_col(r, count)
        total = sum(lens)
        keys = _decode_column(r, table, td[1], total) if total > 0 else []
        vals = _decode_column(r, table, td[2], total) if total > 0 else []
        out = []
        pos = 0
        for l in lens:
            out.append({str(keys[pos + j]): vals[pos + j] for j in range(l)})
            pos += l
        return out
    if tag == "struct":
        return _decode_struct_column(r, table, td[1], count)
    if tag == "enum":
        slots = _decode_u64_col(r, count)
        variants = td[1]
        counts = [0] * len(variants)
        for s in slots:
            counts[s] += 1
        payloads: list[list[Any]] = [[] for _ in range(len(variants))]
        for s, vcnt in enumerate(counts):
            if vcnt == 0:
                continue
            _, name, vk, payload = variants[s]
            if vk == "unit":
                payloads[s] = [name] * vcnt
            elif vk == "newtype":
                payloads[s] = [{name: v} for v in _decode_column(r, table, payload, vcnt)]
            elif vk == "tuple":
                cols = [_decode_column(r, table, e, vcnt) for e in payload]
                payloads[s] = [{name: [c[i] for c in cols]} for i in range(vcnt)]
            else:
                structs = _decode_struct_column(r, table, payload, vcnt)
                payloads[s] = [{name: obj} for obj in structs]
        cursors = [0] * len(variants)
        out = []
        for s in slots:
            out.append(payloads[s][cursors[s]])
            cursors[s] += 1
        return out
    raise ValueError(f"LKW unknown TypeDef: {tag}")


def decode_wire(data: bytes | bytearray | memoryview) -> Any:
    """Decodes any self-describing LKW v1 binary frame (uncompressed, LZ4, or Raw Deflate)."""
    raw = memoryview(data)
    if len(raw) < 2:
        raise ValueError("LKW frame truncated")
    if raw[0] != _MAGIC:
        raise ValueError(f"LKW invalid magic: {raw[0]}")
    flags = raw[1]
    if (flags & _FLAG_VERSION_MASK) != _VERSION:
        raise ValueError("LKW unsupported version")
    if (flags & _FLAG_RESERVED_MASK) != 0:
        raise ValueError("LKW reserved flags set")
    if not (flags & _FLAG_SELF_DESCRIBING):
        raise ValueError("LKW frame is not self-describing")
    comp = flags & _FLAG_COMP_MASK
    r = _Reader(raw[2:])
    if flags & _FLAG_HAS_SCHEMA_HASH:
        r.read_slice(8)
    if comp == _FLAG_COMP_NONE:
        body: bytes | memoryview = r.buf[r.pos :]
    elif comp == _FLAG_COMP_LZ4:
        expected = r.read_uvarint()
        body = lz4_decompress(r.buf[r.pos :], expected)
    elif comp == _FLAG_COMP_DEFLATE:
        expected = r.read_uvarint()
        body = zlib.decompress(bytes(r.buf[r.pos :]), -15)
        if len(body) != expected:
            raise ValueError(f"LKW deflate decoded {len(body)} bytes, expected {expected}")
    else:
        raise ValueError(f"LKW unsupported compression: {comp}")
    br = _Reader(body)
    table = _decode_schema_table(br)
    root_ty = br.read_uvarint()
    val = _decode_row(br, table, root_ty)
    br.finish()
    return val


# ---------------------------------------------------------------------------
# Self-describing LKW v1 encoder (with columnar SoA for lists of dicts)
# ---------------------------------------------------------------------------


def _write_uvarint(out: bytearray, v: int) -> None:
    x = _as_u64(v)
    while x >= 0x80:
        out.append((x & 0x7F) | 0x80)
        x >>= 7
    out.append(x)


def _write_svarint(out: bytearray, v: int) -> None:
    s = _as_i64(v)
    zz = _as_u64((s << 1) ^ (s >> 63))
    _write_uvarint(out, zz)


def _write_str(out: bytearray, s: str) -> None:
    b = s.encode("utf-8")
    _write_uvarint(out, len(b))
    out.extend(b)


def _write_framed(out: bytearray, codec: int, payload: bytes | bytearray) -> None:
    out.append(codec)
    _write_uvarint(out, len(payload))
    out.extend(payload)


def _encode_dyn(out: bytearray, value: Any) -> None:
    if value is None:
        out.append(0x00)
    elif isinstance(value, bool):
        out.append(0x02 if value else 0x01)
    elif isinstance(value, int):
        out.append(0x03)
        _write_svarint(out, value)
    elif isinstance(value, float):
        out.append(0x05)
        out.extend(struct.pack("<d", value))
    elif isinstance(value, str):
        out.append(0x07)
        _write_str(out, value)
    elif isinstance(value, (bytes, bytearray)):
        out.append(0x08)
        _write_uvarint(out, len(value))
        out.extend(value)
    elif isinstance(value, (list, tuple)):
        out.append(0x09)
        _write_uvarint(out, len(value))
        for item in value:
            _encode_dyn(out, item)
    elif isinstance(value, Mapping):
        out.append(0x0A)
        _write_uvarint(out, len(value))
        for k, v in value.items():
            out.append(0x07)
            _write_str(out, str(k))
            _encode_dyn(out, v)
    else:
        out.append(0x00)


def _infer_col_kind(values: list[Any]) -> str:
    kind: str | None = None
    for v in values:
        if v is None:
            return "dyn"
        if isinstance(v, bool):
            k = "bool"
        elif isinstance(v, int):
            k = "i64"
        elif isinstance(v, float):
            k = "f64"
        elif isinstance(v, str):
            k = "str"
        else:
            return "dyn"
        if kind is None:
            kind = k
        elif kind != k:
            if {kind, k} == {"i64", "f64"}:
                kind = "f64"
            else:
                return "dyn"
    return kind or "dyn"


def _encode_typed_col(out: bytearray, kind: str, values: list[Any]) -> None:
    if kind == "bool":
        trues = sum(1 for v in values if v)
        if trues == 0:
            _write_framed(out, 0, b"")
        elif trues == len(values):
            _write_framed(out, 1, b"")
        else:
            bm = bytearray((len(values) + 7) // 8)
            for i, v in enumerate(values):
                if v:
                    bm[i >> 3] |= 1 << (i & 7)
            _write_framed(out, 2, bm)
    elif kind == "i64":
        if values and all(v == values[0] for v in values):
            p = bytearray()
            _write_svarint(p, values[0])
            _write_framed(out, 1, p)
        else:
            p = bytearray()
            for v in values:
                _write_svarint(p, v)
            _write_framed(out, 0, p)
    elif kind == "f64":
        if values and all(v == values[0] for v in values):
            _write_framed(out, 1, struct.pack("<d", float(values[0])))
        else:
            _write_framed(out, 0, struct.pack(f"<{len(values)}d", *(float(v) for v in values)))
    elif kind == "str":
        if values and all(v == values[0] for v in values):
            p = bytearray()
            _write_str(p, values[0])
            _write_framed(out, 1, p)
        else:
            enc = [s.encode("utf-8") for s in values]
            lens = bytearray()
            for b in enc:
                _write_uvarint(lens, len(b))
            p = bytearray()
            _write_framed(p, 0, lens)
            for b in enc:
                p.extend(b)
            _write_framed(out, 0, p)
    else:
        p = bytearray()
        for v in values:
            _encode_dyn(p, v)
        _write_framed(out, 0, p)


_KIND_TYPE_ID = {"bool": _T_BOOL, "i64": _T_I64, "f64": _T_F64, "str": _T_STR, "dyn": _T_DYN}


def encode_wire(value: Any, transport: WireTransport = "wire") -> bytes:
    """Encodes ``value`` into a self-describing LKW v1 binary frame."""
    schema_defs: list[bytes] = []

    def add_def(raw: bytes) -> int:
        tid = _FIRST_COMPOUND + len(schema_defs)
        schema_defs.append(raw)
        return tid

    def add_struct_def(fields: list[tuple[str, int]]) -> int:
        d = bytearray([0x17])
        _write_uvarint(d, len(fields))
        for name, ty in fields:
            _write_str(d, name)
            _write_uvarint(d, ty)
            d.append(0)
        return add_def(bytes(d))

    def add_seq_def(elem_ty: int) -> int:
        d = bytearray([0x13])
        _write_uvarint(d, elem_ty)
        return add_def(bytes(d))

    def encode_node(val: Any, out: bytearray) -> int:
        if isinstance(val, list) and len(val) >= 4 and all(isinstance(r, Mapping) for r in val):
            keys: list[str] = []
            seen: set[str] = set()
            for row in val:
                for k in row:
                    sk = str(k)
                    if sk not in seen:
                        seen.add(sk)
                        keys.append(sk)
            kinds = [_infer_col_kind([r.get(k) for r in val]) for k in keys]
            struct_ty = add_struct_def([(k, _KIND_TYPE_ID[kd]) for k, kd in zip(keys, kinds)])
            seq_ty = add_seq_def(struct_ty)
            _write_uvarint(out, (len(val) << 1) | 1)
            _write_uvarint(out, len(keys))
            for k, kd in zip(keys, kinds):
                fbuf = bytearray()
                _encode_typed_col(fbuf, kd, [r.get(k) for r in val])
                _write_uvarint(out, len(fbuf))
                out.extend(fbuf)
            return seq_ty
        if isinstance(val, Mapping):
            field_defs: list[tuple[str, int]] = []
            field_bufs: list[bytearray] = []
            bool_flags: list[bool] = []
            for k, v in val.items():
                name = str(k)
                if isinstance(v, bool):
                    field_defs.append((name, _T_BOOL))
                    bool_flags.append(v)
                    field_bufs.append(bytearray())
                else:
                    fw = bytearray()
                    ty = encode_node(v, fw)
                    field_defs.append((name, ty))
                    field_bufs.append(fw)
            struct_ty = add_struct_def(field_defs)
            if bool_flags:
                mask = bytearray((len(bool_flags) + 7) // 8)
                for i, b in enumerate(bool_flags):
                    if b:
                        mask[i >> 3] |= 1 << (i & 7)
                out.extend(mask)
            for fb in field_bufs:
                if fb:
                    out.extend(fb)
            return struct_ty
        _encode_dyn(out, val)
        return _T_DYN

    data = bytearray()
    root_ty = encode_node(value, data)
    body = bytearray()
    _write_uvarint(body, len(schema_defs))
    for d in schema_defs:
        body.extend(d)
    _write_uvarint(body, root_ty)
    body.extend(data)
    body_bytes = bytes(body)

    flags = _VERSION | _FLAG_SELF_DESCRIBING
    payload = body_bytes
    compressed = False
    if transport in ("wire", "wire+lz4") and len(body_bytes) >= 384:
        c = lz4_compress(body_bytes)
        if len(c) + 16 < len(body_bytes):
            flags |= _FLAG_COMP_LZ4
            payload = c
            compressed = True
    elif transport == "wire+deflate" and len(body_bytes) >= 192:
        co = zlib.compressobj(6, zlib.DEFLATED, -15)
        c = co.compress(body_bytes) + co.flush()
        if len(c) + 16 < len(body_bytes):
            flags |= _FLAG_COMP_DEFLATE
            payload = c
            compressed = True

    frame = bytearray([_MAGIC, flags])
    if compressed:
        _write_uvarint(frame, len(body_bytes))
    frame.extend(payload)
    return bytes(frame)
