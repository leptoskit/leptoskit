// LKW v1 (LeptosKit Wire Format) zero-dependency binary columnar codec for Dart.
//
// Media type: `application/vnd.leptoskit.wire.v1`
// Decodes all LKW v1 row and adaptive columnar codecs plus pure-Dart LZ4 and
// stdlib Raw Deflate (`dart:io` ZLibCodec(raw: true)).

import 'dart:convert';
import 'dart:io' show ZLibCodec;
import 'dart:typed_data';

/// HTTP media type for LKW v1 binary RPC frames.
const String wireContentType = 'application/vnd.leptoskit.wire.v1';

/// Wire transport selection for [Client].
enum WireTransport {
  /// Standard JSON (`application/json`).
  json,

  /// LKW v1 binary columnar wire (`application/vnd.leptoskit.wire.v1`) with
  /// smart Auto-LZ4 (skips payloads < 384 B and incompressible data).
  wire,

  /// Uncompressed LKW v1 binary wire (`compress=none`).
  wireRaw,

  /// Explicit alias for [wire] (smart Auto-LZ4).
  wireLz4,

  /// Raw-Deflate-compressed LKW v1 binary wire.
  wireDeflate,
}

/// Returns the HTTP `Accept` header for [transport].
String wireAcceptHeader(WireTransport transport) {
  switch (transport) {
    case WireTransport.wire:
      return wireContentType;
    case WireTransport.wireRaw:
      return '$wireContentType; compress=none';
    case WireTransport.wireLz4:
      return '$wireContentType; compress=lz4';
    case WireTransport.wireDeflate:
      return '$wireContentType; compress=deflate';
    case WireTransport.json:
      return 'application/json';
  }
}

const int _magic = 0x4C;
const int _version = 1;
const int _flagVersionMask = 0x03;
const int _flagSelfDescribing = 0x04;
const int _flagCompMask = 0x18;
const int _flagCompNone = 0x00;
const int _flagCompLz4 = 0x08;
const int _flagCompDeflate = 0x10;
const int _flagHasSchemaHash = 0x20;
const int _flagReservedMask = 0xC0;

const int _tUnit = 0;
const int _tBool = 1;
const int _tU8 = 2;
const int _tU16 = 3;
const int _tU32 = 4;
const int _tU64 = 5;
const int _tU128 = 6;
const int _tI8 = 7;
const int _tI16 = 8;
const int _tI32 = 9;
const int _tI64 = 10;
const int _tI128 = 11;
const int _tF32 = 12;
const int _tF64 = 13;
const int _tChar = 14;
const int _tStr = 15;
const int _tBytes = 16;
const int _tDyn = 17;
const int _firstCompound = 18;

const List<double> _pow10 = <double>[
  1.0,
  10.0,
  100.0,
  1000.0,
  10000.0,
  100000.0,
  1000000.0,
];

final ByteData _f32Scratch = ByteData(4);
final ByteData _f64Scratch = ByteData(8);

double _f32Round(double v) {
  _f32Scratch.setFloat32(0, v, Endian.little);
  return _f32Scratch.getFloat32(0, Endian.little);
}

final class _FieldDef {
  _FieldDef(this.name, this.ty, this.hasSkips);
  final String name;
  final int ty;
  final bool hasSkips;
}

final class _VariantDef {
  _VariantDef(this.index, this.name, this.kind,
      {this.inner = 0, this.elems = const [], this.fields = const []});
  final int index;
  final String name;
  final int kind; // 0=unit, 1=newtype, 2=tuple, 3=struct
  final int inner;
  final List<int> elems;
  final List<_FieldDef> fields;
}

final class _TypeDef {
  _TypeDef(this.tag,
      {this.length = 0,
      this.elem = 0,
      this.key = 0,
      this.value = 0,
      this.elems = const [],
      this.fields = const [],
      this.variants = const []});
  final int tag;
  final int length;
  final int elem;
  final int key;
  final int value;
  final List<int> elems;
  final List<_FieldDef> fields;
  final List<_VariantDef> variants;
}

final class _Reader {
  _Reader(this.buf) : view = ByteData.sublistView(buf);
  final Uint8List buf;
  final ByteData view;
  int pos = 0;

  int get remaining => buf.length - pos;

  void finish() {
    if (pos != buf.length) {
      throw FormatException('LKW trailing bytes: ${buf.length - pos}');
    }
  }

  int readU8() {
    if (pos >= buf.length) throw const FormatException('LKW truncated');
    return buf[pos++];
  }

  bool readBool() {
    final b = readU8();
    if (b == 0) return false;
    if (b == 1) return true;
    throw FormatException('LKW invalid bool byte: $b');
  }

  Uint8List readSlice(int len) {
    if (len < 0 || pos + len > buf.length) {
      throw const FormatException('LKW truncated');
    }
    final out = Uint8List.sublistView(buf, pos, pos + len);
    pos += len;
    return out;
  }

  int readUvarint() {
    var result = 0;
    var shift = 0;
    for (var i = 0; i < 10; i++) {
      final b = readU8();
      if (i == 9 && b > 1) throw const FormatException('LKW u64 varint overflow');
      result |= (b & 0x7F) << shift;
      if ((b & 0x80) == 0) return result;
      shift += 7;
    }
    throw const FormatException('LKW invalid varint');
  }

  int readSvarint() {
    final u = readUvarint();
    return (u >>> 1) ^ -(u & 1);
  }

  BigInt readUvarint128() {
    var result = BigInt.zero;
    var shift = 0;
    for (var i = 0; i < 19; i++) {
      final b = readU8();
      if (i == 18 && b > 3) {
        throw const FormatException('LKW u128 varint overflow');
      }
      result |= BigInt.from(b & 0x7F) << shift;
      if ((b & 0x80) == 0) return result;
      shift += 7;
    }
    throw const FormatException('LKW invalid u128 varint');
  }

  BigInt readSvarint128() {
    final u = readUvarint128();
    final odd = (u & BigInt.one) != BigInt.zero;
    final shifted = u >> 1;
    return odd ? -(shifted + BigInt.one) : shifted;
  }

  double readF32() {
    if (pos + 4 > buf.length) throw const FormatException('LKW truncated');
    final v = view.getFloat32(pos, Endian.little);
    pos += 4;
    return v;
  }

  double readF64() {
    if (pos + 8 > buf.length) throw const FormatException('LKW truncated');
    final v = view.getFloat64(pos, Endian.little);
    pos += 8;
    return v;
  }

  String readStr() {
    final len = readUvarint();
    return utf8.decode(readSlice(len));
  }
}

/// Pure-Dart LZ4 raw block decompressor.
Uint8List lz4Decompress(Uint8List input, int expectedLen) {
  final out = Uint8List(expectedLen);
  var ip = 0;
  var op = 0;
  while (ip < input.length) {
    final token = input[ip++];
    var litLen = token >>> 4;
    if (litLen == 15) {
      while (true) {
        if (ip >= input.length) {
          throw const FormatException('LZ4 truncated literal length');
        }
        final b = input[ip++];
        litLen += b;
        if (b != 255) break;
      }
    }
    if (ip + litLen > input.length || op + litLen > expectedLen) {
      throw const FormatException('LZ4 literal out of bounds');
    }
    out.setRange(op, op + litLen, input, ip);
    ip += litLen;
    op += litLen;
    if (ip == input.length) break;
    if (ip + 2 > input.length) {
      throw const FormatException('LZ4 truncated match offset');
    }
    final offset = input[ip] | (input[ip + 1] << 8);
    ip += 2;
    if (offset == 0 || offset > op) {
      throw const FormatException('LZ4 invalid match offset');
    }
    var matchLen = (token & 0x0F) + 4;
    if ((token & 0x0F) == 15) {
      while (true) {
        if (ip >= input.length) {
          throw const FormatException('LZ4 truncated match length');
        }
        final b = input[ip++];
        matchLen += b;
        if (b != 255) break;
      }
    }
    if (op + matchLen > expectedLen) {
      throw const FormatException('LZ4 match overrun');
    }
    if (offset >= matchLen) {
      out.setRange(op, op + matchLen, out, op - offset);
      op += matchLen;
    } else {
      for (var i = 0; i < matchLen; i++) {
        out[op] = out[op - offset];
        op++;
      }
    }
  }
  if (op != expectedLen) {
    throw FormatException('LZ4 decoded $op bytes, expected $expectedLen');
  }
  return out;
}

/// Pure-Dart LZ4 raw block compressor.
Uint8List lz4Compress(Uint8List input) {
  final n = input.length;
  final out = BytesBuilder(copy: false);
  void writeExtra(int rem) {
    var r = rem;
    while (r >= 255) {
      out.addByte(255);
      r -= 255;
    }
    out.addByte(r);
  }

  if (n < 13) {
    out.addByte((n < 15 ? n : 15) << 4);
    if (n >= 15) writeExtra(n - 15);
    out.add(input);
    return out.toBytes();
  }
  final table = Int32List(4096)..fillRange(0, 4096, -1);
  var anchor = 0;
  var pos = 0;
  final matchLimit = n - 5;
  final mfLimit = n - 12;
  while (pos <= mfLimit) {
    final seq = (input[pos] |
            (input[pos + 1] << 8) |
            (input[pos + 2] << 16) |
            (input[pos + 3] << 24)) &
        0xFFFFFFFF;
    final h = ((seq * 2654435761) & 0xFFFFFFFF) >>> 20;
    final cand = table[h];
    table[h] = pos;
    if (cand >= 0 &&
        pos - cand <= 65535 &&
        input[cand] == input[pos] &&
        input[cand + 1] == input[pos + 1] &&
        input[cand + 2] == input[pos + 2] &&
        input[cand + 3] == input[pos + 3]) {
      var matchLen = 4;
      while (pos + matchLen < matchLimit &&
          input[cand + matchLen] == input[pos + matchLen]) {
        matchLen++;
      }
      final litLen = pos - anchor;
      final mExtra = matchLen - 4;
      out.addByte(((litLen < 15 ? litLen : 15) << 4) |
          (mExtra < 15 ? mExtra : 15));
      if (litLen >= 15) writeExtra(litLen - 15);
      out.add(Uint8List.sublistView(input, anchor, pos));
      final offset = pos - cand;
      out.addByte(offset & 0xFF);
      out.addByte((offset >>> 8) & 0xFF);
      if (mExtra >= 15) writeExtra(mExtra - 15);
      pos += matchLen;
      anchor = pos;
    } else {
      pos++;
    }
  }
  final lastLit = n - anchor;
  out.addByte((lastLit < 15 ? lastLit : 15) << 4);
  if (lastLit >= 15) writeExtra(lastLit - 15);
  out.add(Uint8List.sublistView(input, anchor));
  return out.toBytes();
}

List<_FieldDef> _readFields(_Reader r) {
  final n = r.readUvarint();
  return List<_FieldDef>.generate(
      n, (_) => _FieldDef(r.readStr(), r.readUvarint(), r.readBool()));
}

List<_TypeDef> _decodeSchemaTable(_Reader r) {
  final n = r.readUvarint();
  final types = <_TypeDef>[];
  for (var i = 0; i < n; i++) {
    final tag = r.readU8();
    switch (tag) {
      case 0x11:
        types.add(_TypeDef(tag, length: r.readUvarint()));
      case 0x12:
      case 0x13:
        types.add(_TypeDef(tag, elem: r.readUvarint()));
      case 0x14:
        types.add(_TypeDef(tag, elem: r.readUvarint(), length: r.readUvarint()));
      case 0x15:
        final en = r.readUvarint();
        types.add(_TypeDef(tag,
            elems: List<int>.generate(en, (_) => r.readUvarint())));
      case 0x16:
        types.add(_TypeDef(tag, key: r.readUvarint(), value: r.readUvarint()));
      case 0x17:
        types.add(_TypeDef(tag, fields: _readFields(r)));
      case 0x18:
        final vn = r.readUvarint();
        final variants = <_VariantDef>[];
        for (var j = 0; j < vn; j++) {
          final idx = r.readUvarint();
          final name = r.readStr();
          final vk = r.readU8();
          if (vk == 0) {
            variants.add(_VariantDef(idx, name, 0));
          } else if (vk == 1) {
            variants.add(_VariantDef(idx, name, 1, inner: r.readUvarint()));
          } else if (vk == 2) {
            final en = r.readUvarint();
            variants.add(_VariantDef(idx, name, 2,
                elems: List<int>.generate(en, (_) => r.readUvarint())));
          } else if (vk == 3) {
            variants.add(_VariantDef(idx, name, 3, fields: _readFields(r)));
          } else {
            throw FormatException('LKW invalid variant kind: $vk');
          }
        }
        types.add(_TypeDef(tag, variants: variants));
      default:
        throw FormatException('LKW invalid schema tag: $tag');
    }
  }
  return types;
}

(int, _Reader) _readFramed(_Reader r) {
  final codec = r.readU8();
  final len = r.readUvarint();
  return (codec, _Reader(r.readSlice(len)));
}

List<int> _unpackBits(Uint8List bytes, int count, int width) {
  if (width > 64) throw FormatException('LKW invalid bit width: $width');
  if (width == 0) {
    if (bytes.isNotEmpty) {
      throw const FormatException('LKW trailing bytes in 0-bit bitpack');
    }
    return List<int>.filled(count, 0);
  }
  final expected = (count * width + 7) ~/ 8;
  if (bytes.length != expected) {
    throw FormatException('LKW bitpack length mismatch: ${bytes.length} != $expected');
  }
  final out = List<int>.filled(count, 0);
  final mask = width == 64 ? -1 : (1 << width) - 1;
  var accLo = 0;
  var accHi = 0;
  var bits = 0;
  var pos = 0;
  for (var i = 0; i < count; i++) {
    while (bits < width) {
      final b = bytes[pos++];
      if (bits < 64) {
        accLo |= b << bits;
        if (bits + 8 > 64) {
          accHi |= b >>> (64 - bits);
        }
      } else {
        accHi |= b << (bits - 64);
      }
      bits += 8;
    }
    out[i] = accLo & mask;
    if (width == 64) {
      accLo = accHi;
      accHi = 0;
    } else {
      accLo = (accLo >>> width) | (accHi << (64 - width));
      accHi = accHi >>> width;
    }
    bits -= width;
  }
  return out;
}

List<bool> _decodeBoolCol(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (codec == 0) {
    p.finish();
    return List<bool>.filled(count, false);
  }
  if (codec == 1) {
    p.finish();
    return List<bool>.filled(count, true);
  }
  if (codec == 2) {
    final raw = p.readSlice((count + 7) ~/ 8);
    p.finish();
    return List<bool>.generate(count, (i) => ((raw[i >> 3] >>> (i & 7)) & 1) != 0);
  }
  if (codec == 3) {
    if (count == 0) {
      p.finish();
      return <bool>[];
    }
    var cur = p.readBool();
    final out = <bool>[];
    while (p.remaining > 0) {
      final run = p.readUvarint();
      for (var i = 0; i < run; i++) {
        out.add(cur);
      }
      cur = !cur;
    }
    if (out.length != count) {
      throw const FormatException('LKW invalid bool RLE length');
    }
    return out;
  }
  throw FormatException('LKW unknown bool codec: $codec');
}

Uint8List _decodeU8Col(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (codec == 0) {
    final raw = p.readSlice(count);
    p.finish();
    return Uint8List.fromList(raw);
  }
  if (codec == 1) {
    final v = p.readU8();
    p.finish();
    return Uint8List(count)..fillRange(0, count, v);
  }
  if (codec == 2) {
    final runs = p.readUvarint();
    final out = Uint8List(count);
    var pos = 0;
    for (var i = 0; i < runs; i++) {
      final v = p.readU8();
      final run = p.readUvarint();
      out.fillRange(pos, pos + run, v);
      pos += run;
    }
    p.finish();
    if (pos != count) throw const FormatException('LKW invalid u8 RLE length');
    return out;
  }
  throw FormatException('LKW unknown u8 codec: $codec');
}

List<int> _decodeU64Col(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <int>[];
  }
  switch (codec) {
    case 0:
      final out = List<int>.generate(count, (_) => p.readUvarint());
      p.finish();
      return out;
    case 1:
      final v = p.readUvarint();
      p.finish();
      return List<int>.filled(count, v);
    case 2:
      final runs = p.readUvarint();
      final out = <int>[];
      for (var i = 0; i < runs; i++) {
        final v = p.readUvarint();
        final run = p.readUvarint();
        for (var j = 0; j < run; j++) {
          out.add(v);
        }
      }
      p.finish();
      return out;
    case 3:
      final base = p.readUvarint();
      final w = p.readU8();
      final offsets = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<int>.generate(count, (i) => base + offsets[i]);
    case 4:
      var acc = p.readUvarint();
      final out = List<int>.filled(count, 0);
      out[0] = acc;
      for (var i = 1; i < count; i++) {
        acc += p.readSvarint();
        out[i] = acc;
      }
      p.finish();
      return out;
    case 5:
      var acc = p.readUvarint();
      final minDelta = p.readSvarint();
      final w = p.readU8();
      final deltas = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count - 1, w);
      final out = List<int>.filled(count, 0);
      out[0] = acc;
      for (var i = 0; i < deltas.length; i++) {
        acc += minDelta + deltas[i];
        out[i + 1] = acc;
      }
      return out;
    case 6:
      final dlen = p.readUvarint();
      final dict = List<int>.generate(dlen, (_) => p.readUvarint());
      final w = p.readU8();
      final indices = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<int>.generate(count, (i) => dict[indices[i]]);
    default:
      throw FormatException('LKW unknown u64 codec: $codec');
  }
}

List<int> _decodeI64Col(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <int>[];
  }
  switch (codec) {
    case 0:
      final out = List<int>.generate(count, (_) => p.readSvarint());
      p.finish();
      return out;
    case 1:
      final v = p.readSvarint();
      p.finish();
      return List<int>.filled(count, v);
    case 2:
      final runs = p.readUvarint();
      final out = <int>[];
      for (var i = 0; i < runs; i++) {
        final v = p.readSvarint();
        final run = p.readUvarint();
        for (var j = 0; j < run; j++) {
          out.add(v);
        }
      }
      p.finish();
      return out;
    case 3:
      final base = p.readSvarint();
      final w = p.readU8();
      final offsets = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<int>.generate(count, (i) => base + offsets[i]);
    case 4:
      var acc = p.readSvarint();
      final out = List<int>.filled(count, 0);
      out[0] = acc;
      for (var i = 1; i < count; i++) {
        acc += p.readSvarint();
        out[i] = acc;
      }
      p.finish();
      return out;
    case 5:
      var acc = p.readSvarint();
      final minDelta = p.readSvarint();
      final w = p.readU8();
      final deltas = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count - 1, w);
      final out = List<int>.filled(count, 0);
      out[0] = acc;
      for (var i = 0; i < deltas.length; i++) {
        acc += minDelta + deltas[i];
        out[i + 1] = acc;
      }
      return out;
    case 6:
      final dlen = p.readUvarint();
      final dict = List<int>.generate(dlen, (_) => p.readSvarint());
      final w = p.readU8();
      final indices = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<int>.generate(count, (i) => dict[indices[i]]);
    default:
      throw FormatException('LKW unknown i64 codec: $codec');
  }
}

List<double> _decodeF32Col(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <double>[];
  }
  final scratch = ByteData(4);
  switch (codec) {
    case 0:
      final out = List<double>.generate(count, (_) => p.readF32());
      p.finish();
      return out;
    case 1:
      final v = p.readF32();
      p.finish();
      return List<double>.filled(count, v);
    case 2:
      final runs = p.readUvarint();
      final out = <double>[];
      for (var i = 0; i < runs; i++) {
        final v = p.readF32();
        final run = p.readUvarint();
        for (var j = 0; j < run; j++) {
          out.add(v);
        }
      }
      p.finish();
      return out;
    case 3:
      scratch.setFloat32(0, p.readF32(), Endian.little);
      var prev = scratch.getUint32(0, Endian.little);
      final out = List<double>.filled(count, 0.0);
      out[0] = scratch.getFloat32(0, Endian.little);
      for (var i = 1; i < count; i++) {
        final mask = p.readU8();
        var x = 0;
        for (var b = 0; b < 4; b++) {
          if (((mask >>> b) & 1) != 0) {
            x |= p.readU8() << (b * 8);
          }
        }
        prev = (prev ^ x) & 0xFFFFFFFF;
        scratch.setUint32(0, prev, Endian.little);
        out[i] = scratch.getFloat32(0, Endian.little);
      }
      p.finish();
      return out;
    case 4:
      final dlen = p.readUvarint();
      final dict = List<double>.generate(dlen, (_) => p.readF32());
      final w = p.readU8();
      final indices = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<double>.generate(count, (i) => dict[indices[i]]);
    case 5:
      final scale = p.readU8();
      final factor = _f32Round(_pow10[scale]);
      final ints = _decodeI64Col(p, count);
      p.finish();
      return List<double>.generate(
          count, (i) => _f32Round(_f32Round(ints[i].toDouble()) / factor));
    default:
      throw FormatException('LKW unknown f32 codec: $codec');
  }
}

List<double> _decodeF64Col(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <double>[];
  }
  final scratch = ByteData(8);
  switch (codec) {
    case 0:
      final out = List<double>.generate(count, (_) => p.readF64());
      p.finish();
      return out;
    case 1:
      final v = p.readF64();
      p.finish();
      return List<double>.filled(count, v);
    case 2:
      final runs = p.readUvarint();
      final out = <double>[];
      for (var i = 0; i < runs; i++) {
        final v = p.readF64();
        final run = p.readUvarint();
        for (var j = 0; j < run; j++) {
          out.add(v);
        }
      }
      p.finish();
      return out;
    case 3:
      scratch.setFloat64(0, p.readF64(), Endian.little);
      var prev = scratch.getUint64(0, Endian.little);
      final out = List<double>.filled(count, 0.0);
      out[0] = scratch.getFloat64(0, Endian.little);
      for (var i = 1; i < count; i++) {
        final mask = p.readU8();
        var x = 0;
        for (var b = 0; b < 8; b++) {
          if (((mask >>> b) & 1) != 0) {
            x |= p.readU8() << (b * 8);
          }
        }
        prev ^= x;
        scratch.setUint64(0, prev, Endian.little);
        out[i] = scratch.getFloat64(0, Endian.little);
      }
      p.finish();
      return out;
    case 4:
      final dlen = p.readUvarint();
      final dict = List<double>.generate(dlen, (_) => p.readF64());
      final w = p.readU8();
      final indices = _unpackBits(Uint8List.sublistView(p.buf, p.pos), count, w);
      return List<double>.generate(count, (i) => dict[indices[i]]);
    case 5:
      final scale = p.readU8();
      final factor = _pow10[scale];
      final ints = _decodeI64Col(p, count);
      p.finish();
      return List<double>.generate(count, (i) => ints[i] / factor);
    default:
      throw FormatException('LKW unknown f64 codec: $codec');
  }
}

List<String> _decodeStrCol(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <String>[];
  }
  switch (codec) {
    case 0:
      final lens = _decodeU64Col(p, count);
      final raw = Uint8List.sublistView(p.buf, p.pos);
      final out = List<String>.filled(count, '');
      var off = 0;
      for (var i = 0; i < count; i++) {
        final l = lens[i];
        out[i] = utf8.decode(Uint8List.sublistView(raw, off, off + l));
        off += l;
      }
      if (off != raw.length) {
        throw const FormatException('LKW trailing bytes in str RAW');
      }
      return out;
    case 1:
      final s = p.readStr();
      p.finish();
      return List<String>.filled(count, s);
    case 2:
      final dlen = p.readUvarint();
      final dict = _decodeStrCol(p, dlen);
      final indices = _decodeU64Col(p, count);
      p.finish();
      return List<String>.generate(count, (i) => dict[indices[i]]);
    case 3:
      final shared = _decodeU64Col(p, count);
      final sufLens = _decodeU64Col(p, count);
      final suf = Uint8List.sublistView(p.buf, p.pos);
      final out = List<String>.filled(count, '');
      var prev = Uint8List(0);
      var pos = 0;
      for (var i = 0; i < count; i++) {
        final pre = shared[i];
        final slen = sufLens[i];
        final cur = Uint8List(pre + slen);
        cur.setRange(0, pre, prev, 0);
        cur.setRange(pre, pre + slen, suf, pos);
        pos += slen;
        out[i] = utf8.decode(cur);
        prev = cur;
      }
      if (pos != suf.length) {
        throw const FormatException('LKW trailing bytes in str PREFIX');
      }
      return out;
    default:
      throw FormatException('LKW unknown str codec: $codec');
  }
}

List<List<int>> _decodeBytesCol(_Reader r, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0) {
    p.finish();
    return <List<int>>[];
  }
  switch (codec) {
    case 0:
      final lens = _decodeU64Col(p, count);
      final raw = Uint8List.sublistView(p.buf, p.pos);
      final out = <List<int>>[];
      var off = 0;
      for (var i = 0; i < count; i++) {
        final l = lens[i];
        out.add(List<int>.from(Uint8List.sublistView(raw, off, off + l)));
        off += l;
      }
      return out;
    case 1:
      final b = List<int>.from(p.readSlice(p.readUvarint()));
      p.finish();
      return List<List<int>>.generate(count, (_) => List<int>.from(b));
    case 2:
      final dlen = p.readUvarint();
      final dict = _decodeBytesCol(p, dlen);
      final indices = _decodeU64Col(p, count);
      p.finish();
      return List<List<int>>.generate(count, (i) => List<int>.from(dict[indices[i]]));
    default:
      throw FormatException('LKW unknown bytes codec: $codec');
  }
}

List<List<int>> _decodeFixedBytesCol(_Reader r, int width, int count) {
  final (codec, p) = _readFramed(r);
  if (count == 0 || width == 0) {
    p.finish();
    return List<List<int>>.generate(count, (_) => <int>[]);
  }
  if (codec == 0) {
    final raw = p.readSlice(count * width);
    p.finish();
    return List<List<int>>.generate(
        count, (i) => List<int>.from(Uint8List.sublistView(raw, i * width, (i + 1) * width)));
  }
  if (codec == 1) {
    final chunk = List<int>.from(p.readSlice(width));
    p.finish();
    return List<List<int>>.generate(count, (_) => List<int>.from(chunk));
  }
  if (codec == 2) {
    final dlen = p.readUvarint();
    final raw = p.readSlice(dlen * width);
    final indices = _decodeU64Col(p, count);
    p.finish();
    return List<List<int>>.generate(count, (i) {
      final idx = indices[i];
      return List<int>.from(Uint8List.sublistView(raw, idx * width, (idx + 1) * width));
    });
  }
  throw FormatException('LKW unknown fixed_bytes codec: $codec');
}

Object? _decodeDyn(_Reader r) {
  final tag = r.readU8();
  switch (tag) {
    case 0x00:
      return null;
    case 0x01:
      return false;
    case 0x02:
      return true;
    case 0x03:
      return r.readSvarint();
    case 0x04:
      return r.readUvarint();
    case 0x05:
      return r.readF64();
    case 0x06:
      return r.readF32();
    case 0x07:
      return r.readStr();
    case 0x08:
      return List<int>.from(r.readSlice(r.readUvarint()));
    case 0x09:
      final n = r.readUvarint();
      return List<Object?>.generate(n, (_) => _decodeDyn(r));
    case 0x0A:
      final n = r.readUvarint();
      final m = <String, dynamic>{};
      for (var i = 0; i < n; i++) {
        final k = '${_decodeDyn(r)}';
        m[k] = _decodeDyn(r);
      }
      return m;
    case 0x0B:
      return r.readSvarint128().toInt();
    case 0x0C:
      return r.readUvarint128().toInt();
    case 0x0D:
      return String.fromCharCode(r.readUvarint());
    case 0x0E:
      r.readUvarint();
      final name = r.readStr();
      final payload = _decodeDyn(r);
      return payload == null ? name : <String, dynamic>{name: payload};
    default:
      throw FormatException('LKW unknown dyn tag: $tag');
  }
}

int? _optionInner(List<_TypeDef> table, int ty) {
  if (ty < _firstCompound) return null;
  final td = table[ty - _firstCompound];
  return td.tag == 0x12 ? td.elem : null;
}

Map<String, dynamic> _decodeStructRow(
    _Reader r, List<_TypeDef> table, List<_FieldDef> fields) {
  var bitCount = 0;
  for (final f in fields) {
    if (f.hasSkips) bitCount++;
    if (f.ty == _tBool || _optionInner(table, f.ty) != null) bitCount++;
  }
  final mask = bitCount > 0 ? r.readSlice((bitCount + 7) ~/ 8) : Uint8List(0);
  var bitIdx = 0;
  bool nextBit() {
    final v = ((mask[bitIdx >> 3] >>> (bitIdx & 7)) & 1) != 0;
    bitIdx++;
    return v;
  }

  final present = List<bool>.filled(fields.length, true);
  final flagVal = List<bool>.filled(fields.length, false);
  for (var i = 0; i < fields.length; i++) {
    final f = fields[i];
    if (f.hasSkips) present[i] = nextBit();
    if (f.ty == _tBool || _optionInner(table, f.ty) != null) {
      flagVal[i] = nextBit();
    }
  }
  final obj = <String, dynamic>{};
  for (var i = 0; i < fields.length; i++) {
    if (!present[i]) continue;
    final f = fields[i];
    if (f.ty == _tBool) {
      obj[f.name] = flagVal[i];
    } else {
      final inner = _optionInner(table, f.ty);
      if (inner != null) {
        obj[f.name] = flagVal[i] ? _decodeRow(r, table, inner) : null;
      } else {
        obj[f.name] = _decodeRow(r, table, f.ty);
      }
    }
  }
  return obj;
}

Object? _decodeRow(_Reader r, List<_TypeDef> table, int ty) {
  switch (ty) {
    case _tUnit:
      return null;
    case _tBool:
      return r.readBool();
    case _tU8:
      return r.readU8();
    case _tI8:
      final v = r.readU8();
      return v >= 128 ? v - 256 : v;
    case _tU16:
    case _tU32:
    case _tU64:
      return r.readUvarint();
    case _tI16:
    case _tI32:
    case _tI64:
      return r.readSvarint();
    case _tU128:
      return r.readUvarint128().toInt();
    case _tI128:
      return r.readSvarint128().toInt();
    case _tF32:
      return r.readF32();
    case _tF64:
      return r.readF64();
    case _tChar:
      return String.fromCharCode(r.readUvarint());
    case _tStr:
      return r.readStr();
    case _tBytes:
      return List<int>.from(r.readSlice(r.readUvarint()));
    case _tDyn:
      return _decodeDyn(r);
  }
  final td = table[ty - _firstCompound];
  switch (td.tag) {
    case 0x11:
      return List<int>.from(r.readSlice(td.length));
    case 0x12:
      return r.readBool() ? _decodeRow(r, table, td.elem) : null;
    case 0x13:
      final hdr = r.readUvarint();
      if (hdr == 0) return <Object?>[];
      final n = hdr >>> 1;
      if ((hdr & 1) == 1) return _decodeColumn(r, table, td.elem, n);
      return List<Object?>.generate(n, (_) => _decodeRow(r, table, td.elem));
    case 0x14:
      if (td.elem == _tU8) return List<int>.from(r.readSlice(td.length));
      if (td.elem == _tI8) {
        return r.readSlice(td.length).map((b) => b >= 128 ? b - 256 : b).toList();
      }
      return List<Object?>.generate(td.length, (_) => _decodeRow(r, table, td.elem));
    case 0x15:
      return td.elems.map((e) => _decodeRow(r, table, e)).toList();
    case 0x16:
      final hdr = r.readUvarint();
      if (hdr == 0) return <String, dynamic>{};
      final n = hdr >>> 1;
      final m = <String, dynamic>{};
      if ((hdr & 1) == 1) {
        final ks = _decodeColumn(r, table, td.key, n);
        final vs = _decodeColumn(r, table, td.value, n);
        for (var i = 0; i < n; i++) {
          m['${ks[i]}'] = vs[i];
        }
      } else {
        for (var i = 0; i < n; i++) {
          final k = '${_decodeRow(r, table, td.key)}';
          m[k] = _decodeRow(r, table, td.value);
        }
      }
      return m;
    case 0x17:
      return _decodeStructRow(r, table, td.fields);
    case 0x18:
      final slot = r.readUvarint();
      final vd = td.variants[slot];
      if (vd.kind == 0) return vd.name;
      if (vd.kind == 1) {
        return <String, dynamic>{vd.name: _decodeRow(r, table, vd.inner)};
      }
      if (vd.kind == 2) {
        return <String, dynamic>{
          vd.name: vd.elems.map((e) => _decodeRow(r, table, e)).toList()
        };
      }
      return <String, dynamic>{vd.name: _decodeStructRow(r, table, vd.fields)};
    default:
      throw FormatException('LKW unknown TypeDef tag: ${td.tag}');
  }
}

List<Map<String, dynamic>> _decodeStructColumn(
    _Reader r, List<_TypeDef> table, List<_FieldDef> fields, int count) {
  final wireFields = r.readUvarint();
  final rows = List<Map<String, dynamic>>.generate(count, (_) => <String, dynamic>{});
  for (var fi = 0; fi < wireFields; fi++) {
    final bl = r.readUvarint();
    final fcur = _Reader(r.readSlice(bl));
    if (fi >= fields.length) continue;
    final f = fields[fi];
    if (f.hasSkips) {
      final pres = _decodeBoolCol(fcur, count);
      var pcnt = 0;
      for (final b in pres) {
        if (b) pcnt++;
      }
      final vals = pcnt > 0 ? _decodeColumn(fcur, table, f.ty, pcnt) : const <Object?>[];
      var vi = 0;
      for (var i = 0; i < count; i++) {
        if (pres[i]) rows[i][f.name] = vals[vi++];
      }
    } else {
      final vals = _decodeColumn(fcur, table, f.ty, count);
      for (var i = 0; i < count; i++) {
        rows[i][f.name] = vals[i];
      }
    }
  }
  return rows;
}

List<Object?> _decodeColumn(_Reader r, List<_TypeDef> table, int ty, int count) {
  if (count == 0) return <Object?>[];
  switch (ty) {
    case _tUnit:
      return List<Object?>.filled(count, null);
    case _tBool:
      return _decodeBoolCol(r, count);
    case _tU8:
      return _decodeU8Col(r, count).toList();
    case _tI8:
      return _decodeU8Col(r, count).map((b) => b >= 128 ? b - 256 : b).toList();
    case _tU16:
    case _tU32:
    case _tU64:
      return _decodeU64Col(r, count);
    case _tI16:
    case _tI32:
    case _tI64:
      return _decodeI64Col(r, count);
    case _tU128:
      final (codec, p) = _readFramed(r);
      if (codec == 1) {
        final v = p.readUvarint128().toInt();
        p.finish();
        return List<int>.filled(count, v);
      }
      final out = List<int>.generate(count, (_) => p.readUvarint128().toInt());
      p.finish();
      return out;
    case _tI128:
      final (codec, p) = _readFramed(r);
      if (codec == 1) {
        final v = p.readSvarint128().toInt();
        p.finish();
        return List<int>.filled(count, v);
      }
      final out = List<int>.generate(count, (_) => p.readSvarint128().toInt());
      p.finish();
      return out;
    case _tF32:
      return _decodeF32Col(r, count);
    case _tF64:
      return _decodeF64Col(r, count);
    case _tChar:
      return _decodeU64Col(r, count).map((c) => String.fromCharCode(c)).toList();
    case _tStr:
      return _decodeStrCol(r, count);
    case _tBytes:
      return _decodeBytesCol(r, count);
    case _tDyn:
      final (_, p) = _readFramed(r);
      final out = List<Object?>.generate(count, (_) => _decodeDyn(p));
      p.finish();
      return out;
  }
  final td = table[ty - _firstCompound];
  switch (td.tag) {
    case 0x11:
      return _decodeFixedBytesCol(r, td.length, count);
    case 0x12:
      final pres = _decodeBoolCol(r, count);
      var someCnt = 0;
      for (final b in pres) {
        if (b) someCnt++;
      }
      final vals = someCnt > 0 ? _decodeColumn(r, table, td.elem, someCnt) : const <Object?>[];
      final out = List<Object?>.filled(count, null);
      var vi = 0;
      for (var i = 0; i < count; i++) {
        if (pres[i]) out[i] = vals[vi++];
      }
      return out;
    case 0x13:
      final lens = _decodeU64Col(r, count);
      var total = 0;
      for (final l in lens) {
        total += l;
      }
      final flat = total > 0 ? _decodeColumn(r, table, td.elem, total) : const <Object?>[];
      final out = <List<Object?>>[];
      var pos = 0;
      for (final l in lens) {
        out.add(flat.sublist(pos, pos + l));
        pos += l;
      }
      return out;
    case 0x14:
      final flat = td.length > 0 ? _decodeColumn(r, table, td.elem, count * td.length) : const <Object?>[];
      return List<List<Object?>>.generate(
          count, (i) => flat.sublist(i * td.length, (i + 1) * td.length));
    case 0x15:
      final cols = td.elems.map((e) => _decodeColumn(r, table, e, count)).toList();
      return List<List<Object?>>.generate(
          count, (i) => cols.map((c) => c[i]).toList());
    case 0x16:
      final lens = _decodeU64Col(r, count);
      var total = 0;
      for (final l in lens) {
        total += l;
      }
      final ks = total > 0 ? _decodeColumn(r, table, td.key, total) : const <Object?>[];
      final vs = total > 0 ? _decodeColumn(r, table, td.value, total) : const <Object?>[];
      final out = <Map<String, dynamic>>[];
      var pos = 0;
      for (final l in lens) {
        final m = <String, dynamic>{};
        for (var j = 0; j < l; j++) {
          m['${ks[pos + j]}'] = vs[pos + j];
        }
        out.add(m);
        pos += l;
      }
      return out;
    case 0x17:
      return _decodeStructColumn(r, table, td.fields, count);
    case 0x18:
      final slots = _decodeU64Col(r, count);
      final counts = List<int>.filled(td.variants.length, 0);
      for (final s in slots) {
        counts[s]++;
      }
      final payloads = List<List<Object?>>.filled(td.variants.length, const []);
      for (var s = 0; s < td.variants.length; s++) {
        final vcnt = counts[s];
        if (vcnt == 0) continue;
        final vd = td.variants[s];
        if (vd.kind == 0) {
          payloads[s] = List<Object?>.filled(vcnt, vd.name);
        } else if (vd.kind == 1) {
          final inner = _decodeColumn(r, table, vd.inner, vcnt);
          payloads[s] = List<Object?>.generate(
              vcnt, (i) => <String, dynamic>{vd.name: inner[i]});
        } else if (vd.kind == 2) {
          final cols = vd.elems.map((e) => _decodeColumn(r, table, e, vcnt)).toList();
          payloads[s] = List<Object?>.generate(
              vcnt, (i) => <String, dynamic>{vd.name: cols.map((c) => c[i]).toList()});
        } else {
          final sts = _decodeStructColumn(r, table, vd.fields, vcnt);
          payloads[s] = List<Object?>.generate(
              vcnt, (i) => <String, dynamic>{vd.name: sts[i]});
        }
      }
      final cursors = List<int>.filled(td.variants.length, 0);
      return List<Object?>.generate(count, (i) {
        final s = slots[i];
        return payloads[s][cursors[s]++];
      });
    default:
      throw FormatException('LKW unknown TypeDef tag: ${td.tag}');
  }
}

/// Decodes any self-describing LKW v1 binary frame (uncompressed, LZ4, or Raw Deflate).
Object? decodeWire(Uint8List bytes) {
  if (bytes.length < 2) throw const FormatException('LKW frame truncated');
  if (bytes[0] != _magic) {
    throw FormatException('LKW invalid magic: ${bytes[0]}');
  }
  final flags = bytes[1];
  if ((flags & _flagVersionMask) != _version) {
    throw const FormatException('LKW unsupported version');
  }
  if ((flags & _flagReservedMask) != 0) {
    throw const FormatException('LKW reserved flags set');
  }
  if ((flags & _flagSelfDescribing) == 0) {
    throw const FormatException('LKW frame is not self-describing');
  }
  final r = _Reader(Uint8List.sublistView(bytes, 2));
  if ((flags & _flagHasSchemaHash) != 0) r.readSlice(8);
  final comp = flags & _flagCompMask;
  late final Uint8List body;
  if (comp == _flagCompNone) {
    body = Uint8List.sublistView(r.buf, r.pos);
  } else if (comp == _flagCompLz4) {
    final exp = r.readUvarint();
    body = lz4Decompress(Uint8List.sublistView(r.buf, r.pos), exp);
  } else if (comp == _flagCompDeflate) {
    final exp = r.readUvarint();
    final decoded = ZLibCodec(raw: true).decode(Uint8List.sublistView(r.buf, r.pos));
    if (decoded.length != exp) {
      throw FormatException('LKW deflate decoded ${decoded.length} bytes, expected $exp');
    }
    body = decoded is Uint8List ? decoded : Uint8List.fromList(decoded);
  } else {
    throw FormatException('LKW unsupported compression: $comp');
  }
  final br = _Reader(body);
  final table = _decodeSchemaTable(br);
  final rootTy = br.readUvarint();
  final val = _decodeRow(br, table, rootTy);
  br.finish();
  return val;
}

// ---------------------------------------------------------------------------
// Self-describing LKW v1 encoder (with columnar SoA for lists of maps)
// ---------------------------------------------------------------------------

void _writeUvarint(BytesBuilder out, int value) {
  var v = value;
  while ((v & ~0x7F) != 0) {
    out.addByte((v & 0x7F) | 0x80);
    v = v >>> 7;
  }
  out.addByte(v & 0x7F);
}

void _writeSvarint(BytesBuilder out, int value) {
  final zz = (value << 1) ^ (value >> 63);
  _writeUvarint(out, zz);
}

void _writeStr(BytesBuilder out, String s) {
  final b = utf8.encode(s);
  _writeUvarint(out, b.length);
  out.add(b);
}

void _writeFramed(BytesBuilder out, int codec, Uint8List payload) {
  out.addByte(codec);
  _writeUvarint(out, payload.length);
  out.add(payload);
}

void _encodeDyn(BytesBuilder out, Object? value) {
  if (value == null) {
    out.addByte(0x00);
  } else if (value is bool) {
    out.addByte(value ? 0x02 : 0x01);
  } else if (value is int) {
    out.addByte(0x03);
    _writeSvarint(out, value);
  } else if (value is double) {
    out.addByte(0x05);
    _f64Scratch.setFloat64(0, value, Endian.little);
    out.add(_f64Scratch.buffer.asUint8List());
  } else if (value is String) {
    out.addByte(0x07);
    _writeStr(out, value);
  } else if (value is Uint8List) {
    out.addByte(0x08);
    _writeUvarint(out, value.length);
    out.add(value);
  } else if (value is List) {
    out.addByte(0x09);
    _writeUvarint(out, value.length);
    for (final item in value) {
      _encodeDyn(out, item);
    }
  } else if (value is Map) {
    out.addByte(0x0A);
    _writeUvarint(out, value.length);
    value.forEach((k, v) {
      out.addByte(0x07);
      _writeStr(out, '$k');
      _encodeDyn(out, v);
    });
  } else {
    out.addByte(0x00);
  }
}

String _inferColKind(List<Object?> vals) {
  String? kind;
  for (final v in vals) {
    if (v == null) return 'dyn';
    String k;
    if (v is bool) {
      k = 'bool';
    } else if (v is int) {
      k = 'i64';
    } else if (v is double) {
      k = 'f64';
    } else if (v is String) {
      k = 'str';
    } else {
      return 'dyn';
    }
    if (kind == null) {
      kind = k;
    } else if (kind != k) {
      if ((kind == 'i64' && k == 'f64') || (kind == 'f64' && k == 'i64')) {
        kind = 'f64';
      } else {
        return 'dyn';
      }
    }
  }
  return kind ?? 'dyn';
}

void _encodeTypedCol(BytesBuilder out, String kind, List<Object?> vals) {
  if (kind == 'bool') {
    var trues = 0;
    for (final v in vals) {
      if (v as bool) trues++;
    }
    if (trues == 0) {
      _writeFramed(out, 0, Uint8List(0));
    } else if (trues == vals.length) {
      _writeFramed(out, 1, Uint8List(0));
    } else {
      final bm = Uint8List((vals.length + 7) ~/ 8);
      for (var i = 0; i < vals.length; i++) {
        if (vals[i] as bool) bm[i >> 3] |= 1 << (i & 7);
      }
      _writeFramed(out, 2, bm);
    }
  } else if (kind == 'i64') {
    final p = BytesBuilder(copy: false);
    for (final v in vals) {
      _writeSvarint(p, v as int);
    }
    _writeFramed(out, 0, p.toBytes());
  } else if (kind == 'f64') {
    final bd = ByteData(vals.length * 8);
    for (var i = 0; i < vals.length; i++) {
      bd.setFloat64(i * 8, (vals[i] as num).toDouble(), Endian.little);
    }
    _writeFramed(out, 0, bd.buffer.asUint8List());
  } else if (kind == 'str') {
    final enc = vals.map((s) => utf8.encode(s as String)).toList();
    final lens = BytesBuilder(copy: false);
    for (final b in enc) {
      _writeUvarint(lens, b.length);
    }
    final p = BytesBuilder(copy: false);
    _writeFramed(p, 0, lens.toBytes());
    for (final b in enc) {
      p.add(b);
    }
    _writeFramed(out, 0, p.toBytes());
  } else {
    final p = BytesBuilder(copy: false);
    for (final v in vals) {
      _encodeDyn(p, v);
    }
    _writeFramed(out, 0, p.toBytes());
  }
}

/// Encodes [value] into a self-describing LKW v1 binary frame.
Uint8List encodeWire(Object? value, [WireTransport transport = WireTransport.wire]) {
  final schemaDefs = <Uint8List>[];
  int addDef(Uint8List raw) {
    final id = _firstCompound + schemaDefs.length;
    schemaDefs.add(raw);
    return id;
  }

  int addStructDef(List<(String, int)> fields) {
    final d = BytesBuilder(copy: false)..addByte(0x17);
    _writeUvarint(d, fields.length);
    for (final (name, ty) in fields) {
      _writeStr(d, name);
      _writeUvarint(d, ty);
      d.addByte(0);
    }
    return addDef(d.toBytes());
  }

  int addSeqDef(int elemTy) {
    final d = BytesBuilder(copy: false)..addByte(0x13);
    _writeUvarint(d, elemTy);
    return addDef(d.toBytes());
  }

  const kindType = <String, int>{
    'bool': _tBool,
    'i64': _tI64,
    'f64': _tF64,
    'str': _tStr,
    'dyn': _tDyn,
  };

  int encodeNode(Object? val, BytesBuilder out) {
    if (val is List && val.length >= 4 && val.every((e) => e is Map)) {
      final seen = <String>{};
      final keys = <String>[];
      for (final row in val) {
        for (final k in (row as Map).keys) {
          final sk = '$k';
          if (seen.add(sk)) keys.add(sk);
        }
      }
      final kinds = <String>[];
      final fields = <(String, int)>[];
      for (final k in keys) {
        final col = val.map((r) => (r as Map)[k]).toList();
        final kd = _inferColKind(col);
        kinds.add(kd);
        fields.add((k, kindType[kd]!));
      }
      final structTy = addStructDef(fields);
      final seqTy = addSeqDef(structTy);
      _writeUvarint(out, (val.length << 1) | 1);
      _writeUvarint(out, keys.length);
      for (var fi = 0; fi < keys.length; fi++) {
        final col = val.map((r) => (r as Map)[keys[fi]]).toList();
        final fb = BytesBuilder(copy: false);
        _encodeTypedCol(fb, kinds[fi], col);
        final bytes = fb.toBytes();
        _writeUvarint(out, bytes.length);
        out.add(bytes);
      }
      return seqTy;
    }
    if (val is Map) {
      final fieldDefs = <(String, int)>[];
      final fieldBufs = <Uint8List>[];
      final boolFlags = <bool>[];
      val.forEach((k, v) {
        final name = '$k';
        if (v is bool) {
          fieldDefs.add((name, _tBool));
          boolFlags.add(v);
          fieldBufs.add(Uint8List(0));
        } else {
          final fb = BytesBuilder(copy: false);
          final ty = encodeNode(v, fb);
          fieldDefs.add((name, ty));
          fieldBufs.add(fb.toBytes());
        }
      });
      final structTy = addStructDef(fieldDefs);
      if (boolFlags.isNotEmpty) {
        final mask = Uint8List((boolFlags.length + 7) ~/ 8);
        for (var i = 0; i < boolFlags.length; i++) {
          if (boolFlags[i]) mask[i >> 3] |= 1 << (i & 7);
        }
        out.add(mask);
      }
      for (final fb in fieldBufs) {
        if (fb.isNotEmpty) out.add(fb);
      }
      return structTy;
    }
    _encodeDyn(out, val);
    return _tDyn;
  }

  final data = BytesBuilder(copy: false);
  final rootTy = encodeNode(value, data);
  final bodyBuilder = BytesBuilder(copy: false);
  _writeUvarint(bodyBuilder, schemaDefs.length);
  for (final d in schemaDefs) {
    bodyBuilder.add(d);
  }
  _writeUvarint(bodyBuilder, rootTy);
  bodyBuilder.add(data.toBytes());
  final body = bodyBuilder.toBytes();

  var flags = _version | _flagSelfDescribing;
  var payload = body;
  var compressed = false;
  if ((transport == WireTransport.wire || transport == WireTransport.wireLz4) && body.length >= 384) {
    final c = lz4Compress(body);
    if (c.length + 16 < body.length) {
      flags |= _flagCompLz4;
      payload = c;
      compressed = true;
    }
  } else if (transport == WireTransport.wireDeflate && body.length >= 192) {
    final c = ZLibCodec(raw: true).encode(body);
    if (c.length + 16 < body.length) {
      flags |= _flagCompDeflate;
      payload = c is Uint8List ? c : Uint8List.fromList(c);
      compressed = true;
    }
  }

  final frame = BytesBuilder(copy: false)
    ..addByte(_magic)
    ..addByte(flags);
  if (compressed) _writeUvarint(frame, body.length);
  frame.add(payload);
  return frame.toBytes();
}
