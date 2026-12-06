// LKW v1 (LeptosKit Wire Format) zero-dependency binary columnar codec.
// The generator writes the package clause above this file; it uses only the Go standard library.

import (
	"bytes"
	"compress/flate"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"math/big"
	"strconv"
	"unicode/utf8"
)

// WireContentType is the HTTP media type for LKW v1 binary RPC frames.
const WireContentType = "application/vnd.leptoskit.wire.v1"

// WireTransport selects the HTTP wire encoding for a Client.
type WireTransport string

const (
	// TransportJSON sends and receives standard JSON (default).
	TransportJSON WireTransport = "json"
	// TransportWire sends and receives LKW v1 columnar binary frames with smart Auto-LZ4
	// (automatically skips payloads < 384 B and incompressible data). Recommended default.
	TransportWire WireTransport = "wire"
	// TransportWireRaw sends and receives uncompressed LKW v1 frames (compress=none).
	TransportWireRaw WireTransport = "wire+raw"
	// TransportWireLZ4 is an explicit alias for TransportWire (smart Auto-LZ4).
	TransportWireLZ4 WireTransport = "wire+lz4"
	// TransportWireDeflate sends and receives Raw-Deflate-compressed LKW v1 frames.
	TransportWireDeflate WireTransport = "wire+deflate"
)

func (t WireTransport) isWire() bool {
	return t == TransportWire || t == TransportWireRaw || t == TransportWireLZ4 || t == TransportWireDeflate
}

func (t WireTransport) acceptHeader() string {
	switch t {
	case TransportWire:
		return WireContentType
	case TransportWireRaw:
		return WireContentType + "; compress=none"
	case TransportWireLZ4:
		return WireContentType + "; compress=lz4"
	case TransportWireDeflate:
		return WireContentType + "; compress=deflate"
	default:
		return "application/json"
	}
}

const (
	lkwMagic          byte = 0x4C
	lkwVersion        byte = 1
	lkwVersionMask    byte = 0x03
	lkwSelfDescribing byte = 0x04
	lkwCompMask       byte = 0x18
	lkwCompNone       byte = 0x00
	lkwCompLZ4        byte = 0x08
	lkwCompDeflate    byte = 0x10
	lkwHasSchemaHash  byte = 0x20
	lkwReservedMask   byte = 0xC0

	lkwTUnit         uint32 = 0
	lkwTBool         uint32 = 1
	lkwTU8           uint32 = 2
	lkwTU16          uint32 = 3
	lkwTU32          uint32 = 4
	lkwTU64          uint32 = 5
	lkwTU128         uint32 = 6
	lkwTI8           uint32 = 7
	lkwTI16          uint32 = 8
	lkwTI32          uint32 = 9
	lkwTI64          uint32 = 10
	lkwTI128         uint32 = 11
	lkwTF32          uint32 = 12
	lkwTF64          uint32 = 13
	lkwTChar         uint32 = 14
	lkwTStr          uint32 = 15
	lkwTBytes        uint32 = 16
	lkwTDyn          uint32 = 17
	lkwFirstCompound uint32 = 18
)

var lkwPow10F64 = [7]float64{1, 10, 100, 1_000, 10_000, 100_000, 1_000_000}
var lkwPow10F32 = [7]float32{1, 10, 100, 1_000, 10_000, 100_000, 1_000_000}

type lkwFieldDef struct {
	name     string
	ty       uint32
	hasSkips bool
}

type lkwVariantDef struct {
	index  uint32
	name   string
	kind   byte // 0=unit, 1=newtype, 2=tuple, 3=struct
	inner  uint32
	elems  []uint32
	fields []lkwFieldDef
}

type lkwTypeDef struct {
	tag      byte
	length   uint32
	elem     uint32
	key      uint32
	value    uint32
	elems    []uint32
	fields   []lkwFieldDef
	variants []lkwVariantDef
}

type lkwReader struct {
	buf []byte
	pos int
}

func (r *lkwReader) remaining() int { return len(r.buf) - r.pos }

func (r *lkwReader) finish() error {
	if r.pos != len(r.buf) {
		return fmt.Errorf("LKW trailing bytes: %d", len(r.buf)-r.pos)
	}
	return nil
}

func (r *lkwReader) readU8() (byte, error) {
	if r.pos >= len(r.buf) {
		return 0, errors.New("LKW truncated")
	}
	b := r.buf[r.pos]
	r.pos++
	return b, nil
}

func (r *lkwReader) readBool() (bool, error) {
	b, err := r.readU8()
	if err != nil {
		return false, err
	}
	if b == 0 {
		return false, nil
	}
	if b == 1 {
		return true, nil
	}
	return false, fmt.Errorf("LKW invalid bool byte: %d", b)
}

func (r *lkwReader) readSlice(n int) ([]byte, error) {
	if n < 0 || r.pos+n > len(r.buf) {
		return nil, errors.New("LKW truncated")
	}
	s := r.buf[r.pos : r.pos+n]
	r.pos += n
	return s, nil
}

func (r *lkwReader) readUvarint() (uint64, error) {
	var res uint64
	var shift uint
	for i := 0; i < 10; i++ {
		b, err := r.readU8()
		if err != nil {
			return 0, err
		}
		if i == 9 && b > 1 {
			return 0, errors.New("LKW u64 varint overflow")
		}
		res |= uint64(b&0x7F) << shift
		if b&0x80 == 0 {
			return res, nil
		}
		shift += 7
	}
	return 0, errors.New("LKW invalid varint")
}

func (r *lkwReader) readSvarint() (int64, error) {
	u, err := r.readUvarint()
	if err != nil {
		return 0, err
	}
	return int64(u>>1) ^ -int64(u&1), nil
}

func (r *lkwReader) readUvarint128() (*big.Int, error) {
	res := new(big.Int)
	tmp := new(big.Int)
	var shift uint
	for i := 0; i < 19; i++ {
		b, err := r.readU8()
		if err != nil {
			return nil, err
		}
		if i == 18 && b > 3 {
			return nil, errors.New("LKW u128 varint overflow")
		}
		tmp.SetUint64(uint64(b & 0x7F))
		tmp.Lsh(tmp, shift)
		res.Or(res, tmp)
		if b&0x80 == 0 {
			return res, nil
		}
		shift += 7
	}
	return nil, errors.New("LKW invalid u128 varint")
}

func (r *lkwReader) readSvarint128() (*big.Int, error) {
	u, err := r.readUvarint128()
	if err != nil {
		return nil, err
	}
	odd := u.Bit(0) == 1
	u.Rsh(u, 1)
	if odd {
		u.Neg(u)
		u.Sub(u, big.NewInt(1))
	}
	return u, nil
}

func (r *lkwReader) readF32() (float32, error) {
	s, err := r.readSlice(4)
	if err != nil {
		return 0, err
	}
	return math.Float32frombits(binary.LittleEndian.Uint32(s)), nil
}

func (r *lkwReader) readF64() (float64, error) {
	s, err := r.readSlice(8)
	if err != nil {
		return 0, err
	}
	return math.Float64frombits(binary.LittleEndian.Uint64(s)), nil
}

func (r *lkwReader) readStr() (string, error) {
	n, err := r.readUvarint()
	if err != nil {
		return "", err
	}
	s, err := r.readSlice(int(n))
	if err != nil {
		return "", err
	}
	if !utf8.Valid(s) {
		return "", errors.New("LKW invalid UTF-8")
	}
	return string(s), nil
}

// LZ4Decompress decompresses an LZ4 raw block into expectedLen bytes.
func LZ4Decompress(src []byte, expectedLen int) ([]byte, error) {
	out := make([]byte, 0, expectedLen)
	ip := 0
	for ip < len(src) {
		token := src[ip]
		ip++
		litLen := int(token >> 4)
		if litLen == 15 {
			for {
				if ip >= len(src) {
					return nil, errors.New("LZ4 truncated literal length")
				}
				b := src[ip]
				ip++
				litLen += int(b)
				if b != 255 {
					break
				}
			}
		}
		if ip+litLen > len(src) || len(out)+litLen > expectedLen {
			return nil, errors.New("LZ4 literal out of bounds")
		}
		out = append(out, src[ip:ip+litLen]...)
		ip += litLen
		if ip == len(src) {
			break
		}
		if ip+2 > len(src) {
			return nil, errors.New("LZ4 truncated match offset")
		}
		offset := int(binary.LittleEndian.Uint16(src[ip : ip+2]))
		ip += 2
		if offset == 0 || offset > len(out) {
			return nil, errors.New("LZ4 invalid match offset")
		}
		matchLen := int(token&0x0F) + 4
		if token&0x0F == 15 {
			for {
				if ip >= len(src) {
					return nil, errors.New("LZ4 truncated match length")
				}
				b := src[ip]
				ip++
				matchLen += int(b)
				if b != 255 {
					break
				}
			}
		}
		if len(out)+matchLen > expectedLen {
			return nil, errors.New("LZ4 match overrun")
		}
		if offset >= matchLen {
			start := len(out) - offset
			out = append(out, out[start:start+matchLen]...)
		} else {
			for i := 0; i < matchLen; i++ {
				out = append(out, out[len(out)-offset])
			}
		}
	}
	if len(out) != expectedLen {
		return nil, fmt.Errorf("LZ4 decoded %d bytes, expected %d", len(out), expectedLen)
	}
	return out, nil
}

// LZ4Compress compresses input into an LZ4 raw block.
func LZ4Compress(src []byte) []byte {
	n := len(src)
	out := make([]byte, 0, n)
	writeExtra := func(rem int) {
		for rem >= 255 {
			out = append(out, 255)
			rem -= 255
		}
		out = append(out, byte(rem))
	}
	if n < 13 {
		t := n
		if t > 15 {
			t = 15
		}
		out = append(out, byte(t<<4))
		if n >= 15 {
			writeExtra(n - 15)
		}
		return append(out, src...)
	}
	var table [4096]int
	for i := range table {
		table[i] = -1
	}
	anchor, pos := 0, 0
	matchLimit := n - 5
	mfLimit := n - 12
	for pos <= mfLimit {
		seq := binary.LittleEndian.Uint32(src[pos : pos+4])
		h := (seq * 2654435761) >> 20
		cand := table[h]
		table[h] = pos
		if cand >= 0 && pos-cand <= 65535 &&
			src[cand] == src[pos] && src[cand+1] == src[pos+1] &&
			src[cand+2] == src[pos+2] && src[cand+3] == src[pos+3] {
			matchLen := 4
			for pos+matchLen < matchLimit && src[cand+matchLen] == src[pos+matchLen] {
				matchLen++
			}
			litLen := pos - anchor
			mExtra := matchLen - 4
			lt, mt := litLen, mExtra
			if lt > 15 {
				lt = 15
			}
			if mt > 15 {
				mt = 15
			}
			out = append(out, byte((lt<<4)|mt))
			if litLen >= 15 {
				writeExtra(litLen - 15)
			}
			out = append(out, src[anchor:pos]...)
			offset := uint16(pos - cand)
			out = append(out, byte(offset), byte(offset>>8))
			if mExtra >= 15 {
				writeExtra(mExtra - 15)
			}
			pos += matchLen
			anchor = pos
		} else {
			pos++
		}
	}
	lastLit := n - anchor
	lt := lastLit
	if lt > 15 {
		lt = 15
	}
	out = append(out, byte(lt<<4))
	if lastLit >= 15 {
		writeExtra(lastLit - 15)
	}
	return append(out, src[anchor:]...)
}

func lkwReadFields(r *lkwReader) ([]lkwFieldDef, error) {
	n, err := r.readUvarint()
	if err != nil {
		return nil, err
	}
	fields := make([]lkwFieldDef, int(n))
	for i := range fields {
		name, err := r.readStr()
		if err != nil {
			return nil, err
		}
		ty, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		skips, err := r.readBool()
		if err != nil {
			return nil, err
		}
		fields[i] = lkwFieldDef{name: name, ty: uint32(ty), hasSkips: skips}
	}
	return fields, nil
}

func lkwDecodeSchemaTable(r *lkwReader) ([]lkwTypeDef, error) {
	n, err := r.readUvarint()
	if err != nil {
		return nil, err
	}
	table := make([]lkwTypeDef, int(n))
	for i := range table {
		tag, err := r.readU8()
		if err != nil {
			return nil, err
		}
		td := lkwTypeDef{tag: tag}
		switch tag {
		case 0x11:
			l, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.length = uint32(l)
		case 0x12, 0x13:
			e, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.elem = uint32(e)
		case 0x14:
			e, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			l, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.elem, td.length = uint32(e), uint32(l)
		case 0x15:
			en, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.elems = make([]uint32, int(en))
			for j := range td.elems {
				v, err := r.readUvarint()
				if err != nil {
					return nil, err
				}
				td.elems[j] = uint32(v)
			}
		case 0x16:
			k, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			v, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.key, td.value = uint32(k), uint32(v)
		case 0x17:
			fields, err := lkwReadFields(r)
			if err != nil {
				return nil, err
			}
			td.fields = fields
		case 0x18:
			vn, err := r.readUvarint()
			if err != nil {
				return nil, err
			}
			td.variants = make([]lkwVariantDef, int(vn))
			for j := range td.variants {
				idx, err := r.readUvarint()
				if err != nil {
					return nil, err
				}
				name, err := r.readStr()
				if err != nil {
					return nil, err
				}
				vk, err := r.readU8()
				if err != nil {
					return nil, err
				}
				vd := lkwVariantDef{index: uint32(idx), name: name, kind: vk}
				switch vk {
				case 0:
				case 1:
					in, err := r.readUvarint()
					if err != nil {
						return nil, err
					}
					vd.inner = uint32(in)
				case 2:
					en, err := r.readUvarint()
					if err != nil {
						return nil, err
					}
					vd.elems = make([]uint32, int(en))
					for k := range vd.elems {
						v, err := r.readUvarint()
						if err != nil {
							return nil, err
						}
						vd.elems[k] = uint32(v)
					}
				case 3:
					fields, err := lkwReadFields(r)
					if err != nil {
						return nil, err
					}
					vd.fields = fields
				default:
					return nil, fmt.Errorf("LKW invalid variant kind: %d", vk)
				}
				td.variants[j] = vd
			}
		default:
			return nil, fmt.Errorf("LKW invalid schema tag: %d", tag)
		}
		table[i] = td
	}
	return table, nil
}

func lkwReadFramed(r *lkwReader) (byte, *lkwReader, error) {
	codec, err := r.readU8()
	if err != nil {
		return 0, nil, err
	}
	bl, err := r.readUvarint()
	if err != nil {
		return 0, nil, err
	}
	sl, err := r.readSlice(int(bl))
	if err != nil {
		return 0, nil, err
	}
	return codec, &lkwReader{buf: sl}, nil
}

func lkwUnpackBits(buf []byte, count int, width byte) ([]uint64, error) {
	if width > 64 {
		return nil, fmt.Errorf("LKW invalid bit width: %d", width)
	}
	if width == 0 {
		if len(buf) != 0 {
			return nil, errors.New("LKW trailing bytes in 0-bit bitpack")
		}
		return make([]uint64, count), nil
	}
	expected := (count*int(width) + 7) / 8
	if len(buf) != expected {
		return nil, fmt.Errorf("LKW bitpack len mismatch: %d != %d", len(buf), expected)
	}
	out := make([]uint64, count)
	var mask uint64
	if width == 64 {
		mask = ^uint64(0)
	} else {
		mask = (uint64(1) << width) - 1
	}
	var lo, hi uint64
	bits := 0
	pos := 0
	w := int(width)
	for i := 0; i < count; i++ {
		for bits < w {
			b := uint64(buf[pos])
			pos++
			if bits < 64 {
				lo |= b << uint(bits)
				if bits+8 > 64 {
					hi |= b >> uint(64-bits)
				}
			} else {
				hi |= b << uint(bits-64)
			}
			bits += 8
		}
		out[i] = lo & mask
		if w == 64 {
			lo = hi
			hi = 0
		} else {
			lo = (lo >> uint(w)) | (hi << uint(64-w))
			hi >>= uint(w)
		}
		bits -= w
	}
	return out, nil
}

func lkwDecodeBoolCol(r *lkwReader, count int) ([]bool, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	switch codec {
	case 0:
		return make([]bool, count), p.finish()
	case 1:
		out := make([]bool, count)
		for i := range out {
			out[i] = true
		}
		return out, p.finish()
	case 2:
		raw, err := p.readSlice((count + 7) / 8)
		if err != nil {
			return nil, err
		}
		out := make([]bool, count)
		for i := 0; i < count; i++ {
			out[i] = ((raw[i>>3] >> uint(i&7)) & 1) != 0
		}
		return out, p.finish()
	case 3:
		if count == 0 {
			return nil, p.finish()
		}
		cur, err := p.readBool()
		if err != nil {
			return nil, err
		}
		out := make([]bool, 0, count)
		for p.remaining() > 0 {
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, cur)
			}
			cur = !cur
		}
		if len(out) != count {
			return nil, errors.New("LKW invalid bool RLE length")
		}
		return out, nil
	default:
		return nil, fmt.Errorf("LKW unknown bool codec: %d", codec)
	}
}

func lkwDecodeU8Col(r *lkwReader, count int) ([]byte, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	switch codec {
	case 0:
		sl, err := p.readSlice(count)
		if err != nil {
			return nil, err
		}
		return append([]byte(nil), sl...), p.finish()
	case 1:
		v, err := p.readU8()
		if err != nil {
			return nil, err
		}
		out := bytes.Repeat([]byte{v}, count)
		return out, p.finish()
	case 2:
		runs, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]byte, 0, count)
		for i := 0; i < int(runs); i++ {
			v, err := p.readU8()
			if err != nil {
				return nil, err
			}
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, v)
			}
		}
		if len(out) != count {
			return nil, errors.New("LKW invalid u8 RLE length")
		}
		return out, p.finish()
	default:
		return nil, fmt.Errorf("LKW unknown u8 codec: %d", codec)
	}
}

func lkwDecodeU64Col(r *lkwReader, count int) ([]uint64, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		out := make([]uint64, count)
		for i := range out {
			out[i], err = p.readUvarint()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case 1:
		v, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]uint64, count)
		for i := range out {
			out[i] = v
		}
		return out, p.finish()
	case 2:
		runs, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]uint64, 0, count)
		for i := 0; i < int(runs); i++ {
			v, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, v)
			}
		}
		return out, p.finish()
	case 3:
		base, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		offsets, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		for i, d := range offsets {
			offsets[i] = base + d
		}
		return offsets, nil
	case 4:
		acc, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]uint64, count)
		out[0] = acc
		for i := 1; i < count; i++ {
			d, err := p.readSvarint()
			if err != nil {
				return nil, err
			}
			acc += uint64(d)
			out[i] = acc
		}
		return out, p.finish()
	case 5:
		acc, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		minDelta, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		deltas, err := lkwUnpackBits(p.buf[p.pos:], count-1, w)
		if err != nil {
			return nil, err
		}
		out := make([]uint64, count)
		out[0] = acc
		for i, d := range deltas {
			acc += uint64(minDelta + int64(d))
			out[i+1] = acc
		}
		return out, nil
	case 6:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict := make([]uint64, int(dlen))
		for i := range dict {
			dict[i], err = p.readUvarint()
			if err != nil {
				return nil, err
			}
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		indices, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		out := make([]uint64, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, nil
	default:
		return nil, fmt.Errorf("LKW unknown u64 codec: %d", codec)
	}
}

func lkwDecodeI64Col(r *lkwReader, count int) ([]int64, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		out := make([]int64, count)
		for i := range out {
			out[i], err = p.readSvarint()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case 1:
		v, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		out := make([]int64, count)
		for i := range out {
			out[i] = v
		}
		return out, p.finish()
	case 2:
		runs, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]int64, 0, count)
		for i := 0; i < int(runs); i++ {
			v, err := p.readSvarint()
			if err != nil {
				return nil, err
			}
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, v)
			}
		}
		return out, p.finish()
	case 3:
		base, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		offsets, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		out := make([]int64, count)
		for i, d := range offsets {
			out[i] = base + int64(d)
		}
		return out, nil
	case 4:
		acc, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		out := make([]int64, count)
		out[0] = acc
		for i := 1; i < count; i++ {
			d, err := p.readSvarint()
			if err != nil {
				return nil, err
			}
			acc += d
			out[i] = acc
		}
		return out, p.finish()
	case 5:
		acc, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		minDelta, err := p.readSvarint()
		if err != nil {
			return nil, err
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		deltas, err := lkwUnpackBits(p.buf[p.pos:], count-1, w)
		if err != nil {
			return nil, err
		}
		out := make([]int64, count)
		out[0] = acc
		for i, d := range deltas {
			acc += minDelta + int64(d)
			out[i+1] = acc
		}
		return out, nil
	case 6:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict := make([]int64, int(dlen))
		for i := range dict {
			dict[i], err = p.readSvarint()
			if err != nil {
				return nil, err
			}
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		indices, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		out := make([]int64, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, nil
	default:
		return nil, fmt.Errorf("LKW unknown i64 codec: %d", codec)
	}
}

func lkwDecodeF32Col(r *lkwReader, count int) ([]float32, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		out := make([]float32, count)
		for i := range out {
			out[i], err = p.readF32()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case 1:
		v, err := p.readF32()
		if err != nil {
			return nil, err
		}
		out := make([]float32, count)
		for i := range out {
			out[i] = v
		}
		return out, p.finish()
	case 2:
		runs, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]float32, 0, count)
		for i := 0; i < int(runs); i++ {
			v, err := p.readF32()
			if err != nil {
				return nil, err
			}
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, v)
			}
		}
		return out, p.finish()
	case 3:
		first, err := p.readF32()
		if err != nil {
			return nil, err
		}
		prev := math.Float32bits(first)
		out := make([]float32, count)
		out[0] = first
		for i := 1; i < count; i++ {
			mask, err := p.readU8()
			if err != nil {
				return nil, err
			}
			var x uint32
			for b := 0; b < 4; b++ {
				if (mask>>uint(b))&1 != 0 {
					by, err := p.readU8()
					if err != nil {
						return nil, err
					}
					x |= uint32(by) << uint(b*8)
				}
			}
			prev ^= x
			out[i] = math.Float32frombits(prev)
		}
		return out, p.finish()
	case 4:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict := make([]float32, int(dlen))
		for i := range dict {
			dict[i], err = p.readF32()
			if err != nil {
				return nil, err
			}
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		indices, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		out := make([]float32, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, nil
	case 5:
		scale, err := p.readU8()
		if err != nil {
			return nil, err
		}
		if int(scale) >= len(lkwPow10F32) {
			return nil, fmt.Errorf("LKW invalid f32 scale: %d", scale)
		}
		ints, err := lkwDecodeI64Col(p, count)
		if err != nil {
			return nil, err
		}
		factor := lkwPow10F32[scale]
		out := make([]float32, count)
		for i, v := range ints {
			out[i] = float32(v) / factor
		}
		return out, p.finish()
	default:
		return nil, fmt.Errorf("LKW unknown f32 codec: %d", codec)
	}
}

func lkwDecodeF64Col(r *lkwReader, count int) ([]float64, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		out := make([]float64, count)
		for i := range out {
			out[i], err = p.readF64()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case 1:
		v, err := p.readF64()
		if err != nil {
			return nil, err
		}
		out := make([]float64, count)
		for i := range out {
			out[i] = v
		}
		return out, p.finish()
	case 2:
		runs, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]float64, 0, count)
		for i := 0; i < int(runs); i++ {
			v, err := p.readF64()
			if err != nil {
				return nil, err
			}
			run, err := p.readUvarint()
			if err != nil {
				return nil, err
			}
			for j := 0; j < int(run); j++ {
				out = append(out, v)
			}
		}
		return out, p.finish()
	case 3:
		first, err := p.readF64()
		if err != nil {
			return nil, err
		}
		prev := math.Float64bits(first)
		out := make([]float64, count)
		out[0] = first
		for i := 1; i < count; i++ {
			mask, err := p.readU8()
			if err != nil {
				return nil, err
			}
			var x uint64
			for b := 0; b < 8; b++ {
				if (mask>>uint(b))&1 != 0 {
					by, err := p.readU8()
					if err != nil {
						return nil, err
					}
					x |= uint64(by) << uint(b*8)
				}
			}
			prev ^= x
			out[i] = math.Float64frombits(prev)
		}
		return out, p.finish()
	case 4:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict := make([]float64, int(dlen))
		for i := range dict {
			dict[i], err = p.readF64()
			if err != nil {
				return nil, err
			}
		}
		w, err := p.readU8()
		if err != nil {
			return nil, err
		}
		indices, err := lkwUnpackBits(p.buf[p.pos:], count, w)
		if err != nil {
			return nil, err
		}
		out := make([]float64, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, nil
	case 5:
		scale, err := p.readU8()
		if err != nil {
			return nil, err
		}
		if int(scale) >= len(lkwPow10F64) {
			return nil, fmt.Errorf("LKW invalid f64 scale: %d", scale)
		}
		ints, err := lkwDecodeI64Col(p, count)
		if err != nil {
			return nil, err
		}
		factor := lkwPow10F64[scale]
		out := make([]float64, count)
		for i, v := range ints {
			out[i] = float64(v) / factor
		}
		return out, p.finish()
	default:
		return nil, fmt.Errorf("LKW unknown f64 codec: %d", codec)
	}
}

func lkwDecodeStrCol(r *lkwReader, count int) ([]string, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		lens, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		raw := p.buf[p.pos:]
		out := make([]string, count)
		off := 0
		for i, l := range lens {
			end := off + int(l)
			out[i] = string(raw[off:end])
			off = end
		}
		if off != len(raw) {
			return nil, errors.New("LKW trailing bytes in str RAW")
		}
		return out, nil
	case 1:
		s, err := p.readStr()
		if err != nil {
			return nil, err
		}
		out := make([]string, count)
		for i := range out {
			out[i] = s
		}
		return out, p.finish()
	case 2:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict, err := lkwDecodeStrCol(p, int(dlen))
		if err != nil {
			return nil, err
		}
		indices, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		out := make([]string, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, p.finish()
	case 3:
		shared, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		sufLens, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		suf := p.buf[p.pos:]
		out := make([]string, count)
		var prev []byte
		pos := 0
		for i := 0; i < count; i++ {
			pre := int(shared[i])
			slen := int(sufLens[i])
			cur := make([]byte, pre+slen)
			copy(cur, prev[:pre])
			copy(cur[pre:], suf[pos:pos+slen])
			pos += slen
			out[i] = string(cur)
			prev = cur
		}
		if pos != len(suf) {
			return nil, errors.New("LKW trailing bytes in str PREFIX")
		}
		return out, nil
	default:
		return nil, fmt.Errorf("LKW unknown str codec: %d", codec)
	}
}

func lkwBytesAsInts(b []byte) []int {
	out := make([]int, len(b))
	for i, v := range b {
		out[i] = int(v)
	}
	return out
}

func lkwDecodeBytesCol(r *lkwReader, count int) ([][]int, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 {
		return nil, p.finish()
	}
	switch codec {
	case 0:
		lens, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		raw := p.buf[p.pos:]
		out := make([][]int, count)
		off := 0
		for i, l := range lens {
			out[i] = lkwBytesAsInts(raw[off : off+int(l)])
			off += int(l)
		}
		return out, nil
	case 1:
		l, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		b, err := p.readSlice(int(l))
		if err != nil {
			return nil, err
		}
		ints := lkwBytesAsInts(b)
		out := make([][]int, count)
		for i := range out {
			out[i] = ints
		}
		return out, p.finish()
	case 2:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		dict, err := lkwDecodeBytesCol(p, int(dlen))
		if err != nil {
			return nil, err
		}
		indices, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		out := make([][]int, count)
		for i, idx := range indices {
			out[i] = dict[idx]
		}
		return out, p.finish()
	default:
		return nil, fmt.Errorf("LKW unknown bytes codec: %d", codec)
	}
}

func lkwDecodeFixedBytesCol(r *lkwReader, width int, count int) ([][]int, error) {
	codec, p, err := lkwReadFramed(r)
	if err != nil {
		return nil, err
	}
	if count == 0 || width == 0 {
		out := make([][]int, count)
		return out, p.finish()
	}
	switch codec {
	case 0:
		raw, err := p.readSlice(count * width)
		if err != nil {
			return nil, err
		}
		out := make([][]int, count)
		for i := 0; i < count; i++ {
			out[i] = lkwBytesAsInts(raw[i*width : (i+1)*width])
		}
		return out, p.finish()
	case 1:
		chunk, err := p.readSlice(width)
		if err != nil {
			return nil, err
		}
		ints := lkwBytesAsInts(chunk)
		out := make([][]int, count)
		for i := range out {
			out[i] = ints
		}
		return out, p.finish()
	case 2:
		dlen, err := p.readUvarint()
		if err != nil {
			return nil, err
		}
		raw, err := p.readSlice(int(dlen) * width)
		if err != nil {
			return nil, err
		}
		indices, err := lkwDecodeU64Col(p, count)
		if err != nil {
			return nil, err
		}
		out := make([][]int, count)
		for i, idx := range indices {
			j := int(idx)
			out[i] = lkwBytesAsInts(raw[j*width : (j+1)*width])
		}
		return out, p.finish()
	default:
		return nil, fmt.Errorf("LKW unknown fixed_bytes codec: %d", codec)
	}
}

func lkwDecodeDyn(r *lkwReader) (any, error) {
	tag, err := r.readU8()
	if err != nil {
		return nil, err
	}
	switch tag {
	case 0x00:
		return nil, nil
	case 0x01:
		return false, nil
	case 0x02:
		return true, nil
	case 0x03:
		return r.readSvarint()
	case 0x04:
		return r.readUvarint()
	case 0x05:
		return r.readF64()
	case 0x06:
		v, err := r.readF32()
		return float64(v), err
	case 0x07:
		return r.readStr()
	case 0x08:
		n, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		s, err := r.readSlice(int(n))
		if err != nil {
			return nil, err
		}
		return lkwBytesAsInts(s), nil
	case 0x09:
		n, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		out := make([]any, int(n))
		for i := range out {
			out[i], err = lkwDecodeDyn(r)
			if err != nil {
				return nil, err
			}
		}
		return out, nil
	case 0x0A:
		n, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		obj := make(map[string]any, int(n))
		for i := 0; i < int(n); i++ {
			k, err := lkwDecodeDyn(r)
			if err != nil {
				return nil, err
			}
			v, err := lkwDecodeDyn(r)
			if err != nil {
				return nil, err
			}
			obj[fmt.Sprint(k)] = v
		}
		return obj, nil
	case 0x0B:
		return r.readSvarint128()
	case 0x0C:
		return r.readUvarint128()
	case 0x0D:
		c, err := r.readUvarint()
		return string(rune(c)), err
	case 0x0E:
		if _, err := r.readUvarint(); err != nil {
			return nil, err
		}
		name, err := r.readStr()
		if err != nil {
			return nil, err
		}
		payload, err := lkwDecodeDyn(r)
		if err != nil {
			return nil, err
		}
		if payload == nil {
			return name, nil
		}
		return map[string]any{name: payload}, nil
	default:
		return nil, fmt.Errorf("LKW unknown dyn tag: %d", tag)
	}
}

func lkwOptionInner(table []lkwTypeDef, ty uint32) (uint32, bool) {
	if ty < lkwFirstCompound {
		return 0, false
	}
	td := table[ty-lkwFirstCompound]
	if td.tag == 0x12 {
		return td.elem, true
	}
	return 0, false
}

func lkwDecodeStructRow(r *lkwReader, table []lkwTypeDef, fields []lkwFieldDef) (map[string]any, error) {
	bitCount := 0
	for _, f := range fields {
		if f.hasSkips {
			bitCount++
		}
		if _, isOpt := lkwOptionInner(table, f.ty); f.ty == lkwTBool || isOpt {
			bitCount++
		}
	}
	var mask []byte
	var err error
	if bitCount > 0 {
		mask, err = r.readSlice((bitCount + 7) / 8)
		if err != nil {
			return nil, err
		}
	}
	bitIdx := 0
	nextBit := func() bool {
		v := ((mask[bitIdx>>3] >> uint(bitIdx&7)) & 1) != 0
		bitIdx++
		return v
	}
	present := make([]bool, len(fields))
	flagVal := make([]bool, len(fields))
	for i, f := range fields {
		if f.hasSkips {
			present[i] = nextBit()
		} else {
			present[i] = true
		}
		if _, isOpt := lkwOptionInner(table, f.ty); f.ty == lkwTBool || isOpt {
			flagVal[i] = nextBit()
		}
	}
	obj := make(map[string]any, len(fields))
	for i, f := range fields {
		if !present[i] {
			continue
		}
		if f.ty == lkwTBool {
			obj[f.name] = flagVal[i]
		} else if inner, isOpt := lkwOptionInner(table, f.ty); isOpt {
			if flagVal[i] {
				v, err := lkwDecodeRow(r, table, inner)
				if err != nil {
					return nil, err
				}
				obj[f.name] = v
			} else {
				obj[f.name] = nil
			}
		} else {
			v, err := lkwDecodeRow(r, table, f.ty)
			if err != nil {
				return nil, err
			}
			obj[f.name] = v
		}
	}
	return obj, nil
}

func lkwDecodeRow(r *lkwReader, table []lkwTypeDef, ty uint32) (any, error) {
	switch ty {
	case lkwTUnit:
		return nil, nil
	case lkwTBool:
		return r.readBool()
	case lkwTU8:
		v, err := r.readU8()
		return uint64(v), err
	case lkwTI8:
		v, err := r.readU8()
		return int64(int8(v)), err
	case lkwTU16, lkwTU32, lkwTU64:
		return r.readUvarint()
	case lkwTI16, lkwTI32, lkwTI64:
		return r.readSvarint()
	case lkwTU128:
		return r.readUvarint128()
	case lkwTI128:
		return r.readSvarint128()
	case lkwTF32:
		v, err := r.readF32()
		return float64(v), err
	case lkwTF64:
		return r.readF64()
	case lkwTChar:
		c, err := r.readUvarint()
		return string(rune(c)), err
	case lkwTStr:
		return r.readStr()
	case lkwTBytes:
		n, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		s, err := r.readSlice(int(n))
		if err != nil {
			return nil, err
		}
		return lkwBytesAsInts(s), nil
	case lkwTDyn:
		return lkwDecodeDyn(r)
	}
	td := table[ty-lkwFirstCompound]
	switch td.tag {
	case 0x11:
		s, err := r.readSlice(int(td.length))
		if err != nil {
			return nil, err
		}
		return lkwBytesAsInts(s), nil
	case 0x12:
		b, err := r.readBool()
		if err != nil || !b {
			return nil, err
		}
		return lkwDecodeRow(r, table, td.elem)
	case 0x13:
		hdr, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		if hdr == 0 {
			return []any{}, nil
		}
		n := int(hdr >> 1)
		if hdr&1 == 1 {
			return lkwDecodeColumn(r, table, td.elem, n)
		}
		out := make([]any, n)
		for i := 0; i < n; i++ {
			out[i], err = lkwDecodeRow(r, table, td.elem)
			if err != nil {
				return nil, err
			}
		}
		return out, nil
	case 0x14:
		n := int(td.length)
		if td.elem == lkwTU8 {
			s, err := r.readSlice(n)
			if err != nil {
				return nil, err
			}
			return lkwBytesAsInts(s), nil
		}
		if td.elem == lkwTI8 {
			s, err := r.readSlice(n)
			if err != nil {
				return nil, err
			}
			out := make([]int, n)
			for i, b := range s {
				out[i] = int(int8(b))
			}
			return out, nil
		}
		out := make([]any, n)
		var err error
		for i := 0; i < n; i++ {
			out[i], err = lkwDecodeRow(r, table, td.elem)
			if err != nil {
				return nil, err
			}
		}
		return out, nil
	case 0x15:
		out := make([]any, len(td.elems))
		var err error
		for i, e := range td.elems {
			out[i], err = lkwDecodeRow(r, table, e)
			if err != nil {
				return nil, err
			}
		}
		return out, nil
	case 0x16:
		hdr, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		if hdr == 0 {
			return map[string]any{}, nil
		}
		n := int(hdr >> 1)
		obj := make(map[string]any, n)
		if hdr&1 == 1 {
			ks, err := lkwDecodeColumn(r, table, td.key, n)
			if err != nil {
				return nil, err
			}
			vs, err := lkwDecodeColumn(r, table, td.value, n)
			if err != nil {
				return nil, err
			}
			for i := 0; i < n; i++ {
				obj[fmt.Sprint(ks[i])] = vs[i]
			}
			return obj, nil
		}
		for i := 0; i < n; i++ {
			k, err := lkwDecodeRow(r, table, td.key)
			if err != nil {
				return nil, err
			}
			v, err := lkwDecodeRow(r, table, td.value)
			if err != nil {
				return nil, err
			}
			obj[fmt.Sprint(k)] = v
		}
		return obj, nil
	case 0x17:
		return lkwDecodeStructRow(r, table, td.fields)
	case 0x18:
		slot, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		vd := td.variants[slot]
		switch vd.kind {
		case 0:
			return vd.name, nil
		case 1:
			v, err := lkwDecodeRow(r, table, vd.inner)
			if err != nil {
				return nil, err
			}
			return map[string]any{vd.name: v}, nil
		case 2:
			tup := make([]any, len(vd.elems))
			for i, e := range vd.elems {
				tup[i], err = lkwDecodeRow(r, table, e)
				if err != nil {
					return nil, err
				}
			}
			return map[string]any{vd.name: tup}, nil
		default:
			st, err := lkwDecodeStructRow(r, table, vd.fields)
			if err != nil {
				return nil, err
			}
			return map[string]any{vd.name: st}, nil
		}
	default:
		return nil, fmt.Errorf("LKW unknown TypeDef tag: %d", td.tag)
	}
}

func lkwDecodeStructColumn(r *lkwReader, table []lkwTypeDef, fields []lkwFieldDef, count int) ([]any, error) {
	wireFields, err := r.readUvarint()
	if err != nil {
		return nil, err
	}
	rows := make([]map[string]any, count)
	for i := range rows {
		rows[i] = make(map[string]any, len(fields))
	}
	for fi := 0; fi < int(wireFields); fi++ {
		bl, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		sl, err := r.readSlice(int(bl))
		if err != nil {
			return nil, err
		}
		if fi >= len(fields) {
			continue
		}
		f := fields[fi]
		fcur := &lkwReader{buf: sl}
		if f.hasSkips {
			pres, err := lkwDecodeBoolCol(fcur, count)
			if err != nil {
				return nil, err
			}
			pcnt := 0
			for _, b := range pres {
				if b {
					pcnt++
				}
			}
			var vals []any
			if pcnt > 0 {
				vals, err = lkwDecodeColumn(fcur, table, f.ty, pcnt)
				if err != nil {
					return nil, err
				}
			}
			vi := 0
			for i, b := range pres {
				if b {
					rows[i][f.name] = vals[vi]
					vi++
				}
			}
		} else {
			vals, err := lkwDecodeColumn(fcur, table, f.ty, count)
			if err != nil {
				return nil, err
			}
			for i := 0; i < count; i++ {
				rows[i][f.name] = vals[i]
			}
		}
	}
	out := make([]any, count)
	for i, row := range rows {
		out[i] = row
	}
	return out, nil
}

func lkwDecodeColumn(r *lkwReader, table []lkwTypeDef, ty uint32, count int) ([]any, error) {
	if count == 0 {
		return []any{}, nil
	}
	switch ty {
	case lkwTUnit:
		return make([]any, count), nil
	case lkwTBool:
		bs, err := lkwDecodeBoolCol(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range bs {
			out[i] = v
		}
		return out, nil
	case lkwTU8:
		bs, err := lkwDecodeU8Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range bs {
			out[i] = uint64(v)
		}
		return out, nil
	case lkwTI8:
		bs, err := lkwDecodeU8Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range bs {
			out[i] = int64(int8(v))
		}
		return out, nil
	case lkwTU16, lkwTU32, lkwTU64:
		vs, err := lkwDecodeU64Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case lkwTI16, lkwTI32, lkwTI64:
		vs, err := lkwDecodeI64Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case lkwTU128:
		codec, p, err := lkwReadFramed(r)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		if codec == 1 {
			v, err := p.readUvarint128()
			if err != nil {
				return nil, err
			}
			for i := range out {
				out[i] = v
			}
			return out, p.finish()
		}
		for i := range out {
			out[i], err = p.readUvarint128()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case lkwTI128:
		codec, p, err := lkwReadFramed(r)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		if codec == 1 {
			v, err := p.readSvarint128()
			if err != nil {
				return nil, err
			}
			for i := range out {
				out[i] = v
			}
			return out, p.finish()
		}
		for i := range out {
			out[i], err = p.readSvarint128()
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	case lkwTF32:
		vs, err := lkwDecodeF32Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = float64(v)
		}
		return out, nil
	case lkwTF64:
		vs, err := lkwDecodeF64Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case lkwTChar:
		vs, err := lkwDecodeU64Col(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = string(rune(v))
		}
		return out, nil
	case lkwTStr:
		vs, err := lkwDecodeStrCol(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case lkwTBytes:
		vs, err := lkwDecodeBytesCol(r, count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case lkwTDyn:
		_, p, err := lkwReadFramed(r)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i := range out {
			out[i], err = lkwDecodeDyn(p)
			if err != nil {
				return nil, err
			}
		}
		return out, p.finish()
	}
	td := table[ty-lkwFirstCompound]
	switch td.tag {
	case 0x11:
		vs, err := lkwDecodeFixedBytesCol(r, int(td.length), count)
		if err != nil {
			return nil, err
		}
		out := make([]any, count)
		for i, v := range vs {
			out[i] = v
		}
		return out, nil
	case 0x12:
		pres, err := lkwDecodeBoolCol(r, count)
		if err != nil {
			return nil, err
		}
		someCnt := 0
		for _, b := range pres {
			if b {
				someCnt++
			}
		}
		var vals []any
		if someCnt > 0 {
			vals, err = lkwDecodeColumn(r, table, td.elem, someCnt)
			if err != nil {
				return nil, err
			}
		}
		out := make([]any, count)
		vi := 0
		for i, b := range pres {
			if b {
				out[i] = vals[vi]
				vi++
			}
		}
		return out, nil
	case 0x13:
		lens, err := lkwDecodeU64Col(r, count)
		if err != nil {
			return nil, err
		}
		total := 0
		for _, l := range lens {
			total += int(l)
		}
		var flat []any
		if total > 0 {
			flat, err = lkwDecodeColumn(r, table, td.elem, total)
			if err != nil {
				return nil, err
			}
		}
		out := make([]any, count)
		pos := 0
		for i, l := range lens {
			ln := int(l)
			sl := make([]any, ln)
			copy(sl, flat[pos:pos+ln])
			out[i] = sl
			pos += ln
		}
		return out, nil
	case 0x14:
		n := int(td.length)
		var flat []any
		var err error
		if n > 0 {
			flat, err = lkwDecodeColumn(r, table, td.elem, count*n)
			if err != nil {
				return nil, err
			}
		}
		out := make([]any, count)
		for i := 0; i < count; i++ {
			sl := make([]any, n)
			copy(sl, flat[i*n:(i+1)*n])
			out[i] = sl
		}
		return out, nil
	case 0x15:
		cols := make([][]any, len(td.elems))
		var err error
		for j, e := range td.elems {
			cols[j], err = lkwDecodeColumn(r, table, e, count)
			if err != nil {
				return nil, err
			}
		}
		out := make([]any, count)
		for i := 0; i < count; i++ {
			tup := make([]any, len(cols))
			for j := range cols {
				tup[j] = cols[j][i]
			}
			out[i] = tup
		}
		return out, nil
	case 0x16:
		lens, err := lkwDecodeU64Col(r, count)
		if err != nil {
			return nil, err
		}
		total := 0
		for _, l := range lens {
			total += int(l)
		}
		var ks, vs []any
		if total > 0 {
			ks, err = lkwDecodeColumn(r, table, td.key, total)
			if err != nil {
				return nil, err
			}
			vs, err = lkwDecodeColumn(r, table, td.value, total)
			if err != nil {
				return nil, err
			}
		}
		out := make([]any, count)
		pos := 0
		for i, l := range lens {
			ln := int(l)
			m := make(map[string]any, ln)
			for j := 0; j < ln; j++ {
				m[fmt.Sprint(ks[pos+j])] = vs[pos+j]
			}
			out[i] = m
			pos += ln
		}
		return out, nil
	case 0x17:
		return lkwDecodeStructColumn(r, table, td.fields, count)
	case 0x18:
		slots, err := lkwDecodeU64Col(r, count)
		if err != nil {
			return nil, err
		}
		counts := make([]int, len(td.variants))
		for _, s := range slots {
			counts[s]++
		}
		payloads := make([][]any, len(td.variants))
		for s, vcnt := range counts {
			if vcnt == 0 {
				continue
			}
			vd := td.variants[s]
			switch vd.kind {
			case 0:
				arr := make([]any, vcnt)
				for i := range arr {
					arr[i] = vd.name
				}
				payloads[s] = arr
			case 1:
				in, err := lkwDecodeColumn(r, table, vd.inner, vcnt)
				if err != nil {
					return nil, err
				}
				arr := make([]any, vcnt)
				for i, v := range in {
					arr[i] = map[string]any{vd.name: v}
				}
				payloads[s] = arr
			case 2:
				cols := make([][]any, len(vd.elems))
				for j, e := range vd.elems {
					cols[j], err = lkwDecodeColumn(r, table, e, vcnt)
					if err != nil {
						return nil, err
					}
				}
				arr := make([]any, vcnt)
				for i := 0; i < vcnt; i++ {
					tup := make([]any, len(cols))
					for j := range cols {
						tup[j] = cols[j][i]
					}
					arr[i] = map[string]any{vd.name: tup}
				}
				payloads[s] = arr
			default:
				sts, err := lkwDecodeStructColumn(r, table, vd.fields, vcnt)
				if err != nil {
					return nil, err
				}
				arr := make([]any, vcnt)
				for i, st := range sts {
					arr[i] = map[string]any{vd.name: st}
				}
				payloads[s] = arr
			}
		}
		cursors := make([]int, len(td.variants))
		out := make([]any, count)
		for i, s := range slots {
			out[i] = payloads[s][cursors[s]]
			cursors[s]++
		}
		return out, nil
	default:
		return nil, fmt.Errorf("LKW unknown TypeDef tag: %d", td.tag)
	}
}

// DecodeWire decodes a self-describing LKW v1 binary frame into Go values.
func DecodeWire(data []byte) (any, error) {
	if len(data) < 2 {
		return nil, errors.New("LKW frame truncated")
	}
	if data[0] != lkwMagic {
		return nil, fmt.Errorf("LKW invalid magic: %d", data[0])
	}
	flags := data[1]
	if flags&lkwVersionMask != lkwVersion {
		return nil, errors.New("LKW unsupported version")
	}
	if flags&lkwReservedMask != 0 {
		return nil, errors.New("LKW reserved flags set")
	}
	if flags&lkwSelfDescribing == 0 {
		return nil, errors.New("LKW frame is not self-describing")
	}
	r := &lkwReader{buf: data[2:]}
	if flags&lkwHasSchemaHash != 0 {
		if _, err := r.readSlice(8); err != nil {
			return nil, err
		}
	}
	var body []byte
	var err error
	switch flags & lkwCompMask {
	case lkwCompNone:
		body = r.buf[r.pos:]
	case lkwCompLZ4:
		exp, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		body, err = LZ4Decompress(r.buf[r.pos:], int(exp))
		if err != nil {
			return nil, err
		}
	case lkwCompDeflate:
		exp, err := r.readUvarint()
		if err != nil {
			return nil, err
		}
		fr := flate.NewReader(bytes.NewReader(r.buf[r.pos:]))
		body, err = io.ReadAll(io.LimitReader(fr, int64(exp)+1))
		_ = fr.Close()
		if err != nil {
			return nil, err
		}
		if len(body) != int(exp) {
			return nil, fmt.Errorf("LKW deflate decoded %d bytes, expected %d", len(body), exp)
		}
	default:
		return nil, fmt.Errorf("LKW unsupported compression: %d", flags&lkwCompMask)
	}
	br := &lkwReader{buf: body}
	table, err := lkwDecodeSchemaTable(br)
	if err != nil {
		return nil, err
	}
	rootTy, err := br.readUvarint()
	if err != nil {
		return nil, err
	}
	val, err := lkwDecodeRow(br, table, uint32(rootTy))
	if err != nil {
		return nil, err
	}
	if err := br.finish(); err != nil {
		return nil, err
	}
	return val, nil
}

// DecodeWireInto decodes an LKW v1 binary frame into a typed Go destination.
func DecodeWireInto(data []byte, dst any) error {
	val, err := DecodeWire(data)
	if err != nil {
		return err
	}
	encoded, err := json.Marshal(val)
	if err != nil {
		return err
	}
	return json.Unmarshal(encoded, dst)
}

// ---------------------------------------------------------------------------
// Self-describing LKW v1 encoder (with columnar SoA for object slices)
// ---------------------------------------------------------------------------

func lkwWriteUvarint(out *[]byte, v uint64) {
	for v >= 0x80 {
		*out = append(*out, byte((v&0x7F)|0x80))
		v >>= 7
	}
	*out = append(*out, byte(v))
}

func lkwWriteSvarint(out *[]byte, v int64) {
	zz := uint64((v << 1) ^ (v >> 63))
	lkwWriteUvarint(out, zz)
}

func lkwWriteStr(out *[]byte, s string) {
	lkwWriteUvarint(out, uint64(len(s)))
	*out = append(*out, s...)
}

func lkwWriteFramed(out *[]byte, codec byte, payload []byte) {
	*out = append(*out, codec)
	lkwWriteUvarint(out, uint64(len(payload)))
	*out = append(*out, payload...)
}

func lkwEncodeDyn(out *[]byte, value any) {
	switch v := value.(type) {
	case nil:
		*out = append(*out, 0x00)
	case bool:
		if v {
			*out = append(*out, 0x02)
		} else {
			*out = append(*out, 0x01)
		}
	case json.Number:
		if i, err := strconv.ParseInt(v.String(), 10, 64); err == nil {
			*out = append(*out, 0x03)
			lkwWriteSvarint(out, i)
		} else if f, err := strconv.ParseFloat(v.String(), 64); err == nil {
			*out = append(*out, 0x05)
			var b [8]byte
			binary.LittleEndian.PutUint64(b[:], math.Float64bits(f))
			*out = append(*out, b[:]...)
		} else {
			*out = append(*out, 0x00)
		}
	case int64:
		*out = append(*out, 0x03)
		lkwWriteSvarint(out, v)
	case float64:
		*out = append(*out, 0x05)
		var b [8]byte
		binary.LittleEndian.PutUint64(b[:], math.Float64bits(v))
		*out = append(*out, b[:]...)
	case string:
		*out = append(*out, 0x07)
		lkwWriteStr(out, v)
	case []any:
		*out = append(*out, 0x09)
		lkwWriteUvarint(out, uint64(len(v)))
		for _, item := range v {
			lkwEncodeDyn(out, item)
		}
	case map[string]any:
		*out = append(*out, 0x0A)
		lkwWriteUvarint(out, uint64(len(v)))
		for k, val := range v {
			*out = append(*out, 0x07)
			lkwWriteStr(out, k)
			lkwEncodeDyn(out, val)
		}
	default:
		*out = append(*out, 0x00)
	}
}

func lkwInferColKind(vals []any) string {
	kind := ""
	for _, v := range vals {
		if v == nil {
			return "dyn"
		}
		var k string
		switch t := v.(type) {
		case bool:
			k = "bool"
		case string:
			k = "str"
		case json.Number:
			if _, err := strconv.ParseInt(t.String(), 10, 64); err == nil {
				k = "i64"
			} else {
				k = "f64"
			}
		case float64:
			k = "f64"
		default:
			return "dyn"
		}
		if kind == "" {
			kind = k
		} else if kind != k {
			if (kind == "i64" && k == "f64") || (kind == "f64" && k == "i64") {
				kind = "f64"
			} else {
				return "dyn"
			}
		}
	}
	if kind == "" {
		return "dyn"
	}
	return kind
}

func lkwEncodeTypedCol(out *[]byte, kind string, vals []any) {
	switch kind {
	case "bool":
		trues := 0
		for _, v := range vals {
			if v.(bool) {
				trues++
			}
		}
		if trues == 0 {
			lkwWriteFramed(out, 0, nil)
		} else if trues == len(vals) {
			lkwWriteFramed(out, 1, nil)
		} else {
			bm := make([]byte, (len(vals)+7)/8)
			for i, v := range vals {
				if v.(bool) {
					bm[i>>3] |= 1 << uint(i&7)
				}
			}
			lkwWriteFramed(out, 2, bm)
		}
	case "i64":
		var p []byte
		for _, v := range vals {
			i, _ := strconv.ParseInt(v.(json.Number).String(), 10, 64)
			lkwWriteSvarint(&p, i)
		}
		lkwWriteFramed(out, 0, p)
	case "f64":
		p := make([]byte, 0, len(vals)*8)
		var b [8]byte
		for _, v := range vals {
			var f float64
			switch t := v.(type) {
			case json.Number:
				f, _ = strconv.ParseFloat(t.String(), 64)
			case float64:
				f = t
			}
			binary.LittleEndian.PutUint64(b[:], math.Float64bits(f))
			p = append(p, b[:]...)
		}
		lkwWriteFramed(out, 0, p)
	case "str":
		var lens []byte
		var p []byte
		for _, v := range vals {
			lkwWriteUvarint(&lens, uint64(len(v.(string))))
		}
		lkwWriteFramed(&p, 0, lens)
		for _, v := range vals {
			p = append(p, v.(string)...)
		}
		lkwWriteFramed(out, 0, p)
	default:
		var p []byte
		for _, v := range vals {
			lkwEncodeDyn(&p, v)
		}
		lkwWriteFramed(out, 0, p)
	}
}

// EncodeWire encodes any Go value into a self-describing LKW v1 binary frame.
func EncodeWire(value any, transport WireTransport) ([]byte, error) {
	// Normalize via encoding/json with UseNumber so struct tags, omitempty,
	// and custom MarshalJSON implementations behave identically to JSON mode.
	rawJSON, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	dec := json.NewDecoder(bytes.NewReader(rawJSON))
	dec.UseNumber()
	var tree any
	if err := dec.Decode(&tree); err != nil {
		return nil, err
	}

	var schemaDefs [][]byte
	addDef := func(raw []byte) uint32 {
		id := lkwFirstCompound + uint32(len(schemaDefs))
		schemaDefs = append(schemaDefs, raw)
		return id
	}
	addStructDef := func(names []string, tys []uint32) uint32 {
		d := []byte{0x17}
		lkwWriteUvarint(&d, uint64(len(names)))
		for i, name := range names {
			lkwWriteStr(&d, name)
			lkwWriteUvarint(&d, uint64(tys[i]))
			d = append(d, 0)
		}
		return addDef(d)
	}
	addSeqDef := func(elem uint32) uint32 {
		d := []byte{0x13}
		lkwWriteUvarint(&d, uint64(elem))
		return addDef(d)
	}
	kindToType := map[string]uint32{
		"bool": lkwTBool, "i64": lkwTI64, "f64": lkwTF64, "str": lkwTStr, "dyn": lkwTDyn,
	}

	var encodeNode func(v any, out *[]byte) uint32
	encodeNode = func(v any, out *[]byte) uint32 {
		if arr, ok := v.([]any); ok && len(arr) >= 4 {
			allMaps := true
			for _, item := range arr {
				if _, ok := item.(map[string]any); !ok {
					allMaps = false
					break
				}
			}
			if allMaps {
				seen := map[string]bool{}
				var keys []string
				for _, item := range arr {
					for k := range item.(map[string]any) {
						if !seen[k] {
							seen[k] = true
							keys = append(keys, k)
						}
					}
				}
				kinds := make([]string, len(keys))
				tys := make([]uint32, len(keys))
				for fi, k := range keys {
					col := make([]any, len(arr))
					for ri, item := range arr {
						col[ri] = item.(map[string]any)[k]
					}
					kinds[fi] = lkwInferColKind(col)
					tys[fi] = kindToType[kinds[fi]]
				}
				structTy := addStructDef(keys, tys)
				seqTy := addSeqDef(structTy)
				lkwWriteUvarint(out, (uint64(len(arr))<<1)|1)
				lkwWriteUvarint(out, uint64(len(keys)))
				for fi, k := range keys {
					col := make([]any, len(arr))
					for ri, item := range arr {
						col[ri] = item.(map[string]any)[k]
					}
					var fbuf []byte
					lkwEncodeTypedCol(&fbuf, kinds[fi], col)
					lkwWriteUvarint(out, uint64(len(fbuf)))
					*out = append(*out, fbuf...)
				}
				return seqTy
			}
		}
		if obj, ok := v.(map[string]any); ok {
			names := make([]string, 0, len(obj))
			tys := make([]uint32, 0, len(obj))
			var fieldBufs [][]byte
			var boolFlags []bool
			for k, val := range obj {
				names = append(names, k)
				if b, isBool := val.(bool); isBool {
					tys = append(tys, lkwTBool)
					boolFlags = append(boolFlags, b)
					fieldBufs = append(fieldBufs, nil)
				} else {
					var fb []byte
					ty := encodeNode(val, &fb)
					tys = append(tys, ty)
					fieldBufs = append(fieldBufs, fb)
				}
			}
			structTy := addStructDef(names, tys)
			if len(boolFlags) > 0 {
				mask := make([]byte, (len(boolFlags)+7)/8)
				for i, b := range boolFlags {
					if b {
						mask[i>>3] |= 1 << uint(i&7)
					}
				}
				*out = append(*out, mask...)
			}
			for _, fb := range fieldBufs {
				*out = append(*out, fb...)
			}
			return structTy
		}
		lkwEncodeDyn(out, v)
		return lkwTDyn
	}

	var data []byte
	rootTy := encodeNode(tree, &data)
	var body []byte
	lkwWriteUvarint(&body, uint64(len(schemaDefs)))
	for _, d := range schemaDefs {
		body = append(body, d...)
	}
	lkwWriteUvarint(&body, uint64(rootTy))
	body = append(body, data...)

	flags := lkwVersion | lkwSelfDescribing
	payload := body
	compressed := false
	if (transport == TransportWire || transport == TransportWireLZ4) && len(body) >= 384 {
		c := LZ4Compress(body)
		if len(c)+16 < len(body) {
			flags |= lkwCompLZ4
			payload = c
			compressed = true
		}
	} else if transport == TransportWireDeflate && len(body) >= 192 {
		var buf bytes.Buffer
		fw, err := flate.NewWriter(&buf, flate.DefaultCompression)
		if err == nil {
			_, _ = fw.Write(body)
			_ = fw.Close()
			if buf.Len()+16 < len(body) {
				flags |= lkwCompDeflate
				payload = buf.Bytes()
				compressed = true
			}
		}
	}

	frame := make([]byte, 0, 7+len(payload))
	frame = append(frame, lkwMagic, flags)
	if compressed {
		lkwWriteUvarint(&frame, uint64(len(body)))
	}
	frame = append(frame, payload...)
	return frame, nil
}
