/* Minimal IEEE-754 single precision soft-float for RV32IM.
   Covers the operations the C compiler emits for USTM-1:
   add, sub, mul, div, int/uint to float, float to int, comparisons. */

typedef unsigned int u32;
typedef int i32;

static float u2f(u32 u) { union { u32 u; float f; } v; v.u = u; return v.f; }
static u32 f2u(float f) { union { u32 u; float f; } v; v.f = f; return v.u; }

static int clz32(u32 x) {
    int n = 0;
    if (x == 0) return 32;
    if ((x & 0xffff0000u) == 0) { n += 16; x <<= 16; }
    if ((x & 0xff000000u) == 0) { n += 8; x <<= 8; }
    if ((x & 0xf0000000u) == 0) { n += 4; x <<= 4; }
    if ((x & 0xc0000000u) == 0) { n += 2; x <<= 2; }
    if ((x & 0x80000000u) == 0) { n += 1; }
    return n;
}

static u32 pack_round(u32 sign, int exp, u32 mant, u32 gbits) {
    /* mant has the leading 1 at bit 23; gbits: bit2 guard, bit1 round, bit0 sticky. */
    if (exp <= 0) {
        int sh = 1 - exp;
        if (sh >= 27) return sign << 31;
        u32 ext = (mant << 3) | gbits;
        u32 lost = ext & ((1u << sh) - 1u);
        ext >>= sh;
        if (lost) ext |= 1u;
        mant = ext >> 3;
        gbits = ext & 7u;
        if ((gbits & 4u) != 0u && ((gbits & 3u) != 0u || (mant & 1u) != 0u)) {
            mant++;
        }
        if (mant >= 0x800000u) return (sign << 31) | (1u << 23);
        return (sign << 31) | mant;
    }
    if ((gbits & 4u) != 0u) {
        if ((gbits & 3u) != 0u || (mant & 1u) != 0u) {
            mant++;
            if (mant == 0x1000000u) {
                mant >>= 1;
                exp++;
            }
        }
    }
    if (exp >= 255) {
        return (sign << 31) | 0x7f800000u;
    }
    return (sign << 31) | ((u32)exp << 23) | (mant & 0x7fffffu);
}

static void unpack(u32 u, u32 *sign, int *exp, u32 *mant) {
    *sign = u >> 31;
    *exp = (int)((u >> 23) & 0xffu);
    u32 frac = u & 0x7fffffu;
    if (*exp == 0) {
        if (frac == 0) { *mant = 0; *exp = -127; return; }
        int sh = clz32(frac) - 8;
        frac <<= sh;
        *exp = 1 - sh;
    } else {
        frac |= 0x800000u;
    }
    *mant = frac;
}

static int is_nan(u32 u) { return ((u >> 23) & 0xffu) == 0xffu && (u & 0x7fffffu) != 0u; }

static u32 add_bits(u32 ua, u32 ub, int sub) {
    if (sub) ub ^= 0x80000000u;
    if (is_nan(ua) || is_nan(ub)) return 0x7fc00000u;
    u32 sa, sb; int ea, eb; u32 ma, mb;
    unpack(ua, &sa, &ea, &ma);
    unpack(ub, &sb, &eb, &mb);
    if (ma == 0 && mb == 0) return (sa & sb) << 31;
    if (ma == 0) return ub;
    if (mb == 0) return ua;
    if (ea == 255 || eb == 255) {
        if (ea == 255 && eb == 255 && sa != sb) return 0x7fc00000u;
        return ea == 255 ? ua : ub;
    }
    /* Make |a| >= |b|. */
    if (ea < eb || (ea == eb && ma < mb)) {
        u32 ts = sa, tm = ma; int te = ea;
        sa = sb; ea = eb; ma = mb;
        sb = ts; eb = te; mb = tm;
    }
    ma <<= 3;
    mb <<= 3;
    int diff = ea - eb;
    if (diff >= 28) {
        mb = 1;
    } else if (diff > 0) {
        u32 lost = mb & ((1u << diff) - 1u);
        mb >>= diff;
        if (lost) mb |= 1u;
    }
    u32 res;
    if (sa == sb) {
        res = ma + mb;
    } else {
        res = ma - mb;
    }
    int exp = ea;
    if (res == 0) return 0;
    if (res & 0x8000000u) {
        u32 lost = res & 1u;
        res = (res >> 1) | lost;
        exp++;
    } else {
        while ((res & 0x4000000u) == 0) {
            res <<= 1;
            exp--;
        }
    }
    return pack_round(sa, exp, res >> 3, res & 7u);
}

float __addsf3(float a, float b) { return u2f(add_bits(f2u(a), f2u(b), 0)); }
float __subsf3(float a, float b) { return u2f(add_bits(f2u(a), f2u(b), 1)); }

float __mulsf3(float a, float b) {
    u32 ua = f2u(a), ub = f2u(b);
    if (is_nan(ua) || is_nan(ub)) return u2f(0x7fc00000u);
    u32 sign = (ua ^ ub) >> 31;
    u32 sa, sb; int ea, eb; u32 ma, mb;
    unpack(ua, &sa, &ea, &ma);
    unpack(ub, &sb, &eb, &mb);
    if (ea == 255 || eb == 255) {
        if (ma == 0 || mb == 0) return u2f(0x7fc00000u);
        return u2f((sign << 31) | 0x7f800000u);
    }
    if (ma == 0 || mb == 0) return u2f(sign << 31);
    /* 24 x 24 -> 48 bits using 32-bit multiplies. */
    u32 a_lo = ma & 0xffffu, a_hi = ma >> 16;
    u32 b_lo = mb & 0xffffu, b_hi = mb >> 16;
    u32 p00 = a_lo * b_lo;
    u32 p01 = a_lo * b_hi;
    u32 p10 = a_hi * b_lo;
    u32 p11 = a_hi * b_hi;
    u32 mid = (p00 >> 16) + (p01 & 0xffffu) + (p10 & 0xffffu);
    u32 lo = (p00 & 0xffffu) | (mid << 16);
    u32 hi = p11 + (p01 >> 16) + (p10 >> 16) + (mid >> 16);
    int exp = ea + eb - 127;
    /* Product in [2^46, 2^48): hi holds bits 47..32, lo holds 31..0. */
    u32 mant, gbits;
    if (hi & 0x8000u) {
        mant = (hi << 8) | (lo >> 24);
        gbits = (lo >> 21) & 7u;
        if (lo & 0x1fffffu) gbits |= 1u;
        exp++;
    } else {
        mant = (hi << 9) | (lo >> 23);
        gbits = (lo >> 20) & 7u;
        if (lo & 0xfffffu) gbits |= 1u;
    }
    return u2f(pack_round(sign, exp, mant, gbits));
}

float __divsf3(float a, float b) {
    u32 ua = f2u(a), ub = f2u(b);
    if (is_nan(ua) || is_nan(ub)) return u2f(0x7fc00000u);
    u32 sign = (ua ^ ub) >> 31;
    u32 sa, sb; int ea, eb; u32 ma, mb;
    unpack(ua, &sa, &ea, &ma);
    unpack(ub, &sb, &eb, &mb);
    if (ea == 255) {
        if (ma == 0) return u2f(0x7fc00000u);
        return u2f((sign << 31) | 0x7f800000u);
    }
    if (eb == 255 || mb == 0) {
        if (eb == 255) return u2f(sign << 31);
        return u2f((sign << 31) | 0x7f800000u);
    }
    if (ma == 0) return u2f(sign << 31);
    int exp = ea - eb + 127;
    u32 num = ma;
    if (num < mb) { num <<= 1; exp--; }
    /* q = floor(num * 2^26 / mb), rem tracks the tail exactly: 27 bits. */
    u32 rem = num;
    u32 q = 0;
    for (int i = 0; i < 27; i++) {
        q <<= 1;
        if (rem >= mb) { rem -= mb; q |= 1u; }
        rem <<= 1;
    }
    u32 mant = q >> 3;
    u32 gbits = q & 7u;
    if (rem != 0) gbits |= 1u;
    return u2f(pack_round(sign, exp, mant, gbits));
}

float __floatsisf(i32 value) {
    if (value == 0) return 0.0f;
    u32 sign = value < 0 ? 1u : 0u;
    u32 mag = value < 0 ? (u32)0 - (u32)value : (u32)value;
    int bits = 32 - clz32(mag);
    int exp = 127 + bits - 1;
    u32 mant, gbits;
    if (bits <= 24) {
        mant = mag << (24 - bits);
        gbits = 0;
    } else {
        int sh = bits - 24;
        mant = mag >> sh;
        u32 lost = mag & ((1u << sh) - 1u);
        gbits = ((lost >> (sh - 1)) & 1u) << 2;
        if (sh >= 2) gbits |= ((lost >> (sh - 2)) & 1u) << 1;
        if (sh >= 3 && (lost & ((1u << (sh - 2)) - 1u)) != 0u) gbits |= 1u;
    }
    return u2f(pack_round(sign, exp, mant, gbits));
}

float __floatunsisf(u32 mag) {
    if (mag == 0) return 0.0f;
    int bits = 32 - clz32(mag);
    int exp = 127 + bits - 1;
    u32 mant, gbits;
    if (bits <= 24) {
        mant = mag << (24 - bits);
        gbits = 0;
    } else {
        int sh = bits - 24;
        mant = mag >> sh;
        u32 lost = mag & ((1u << sh) - 1u);
        gbits = ((lost >> (sh - 1)) & 1u) << 2;
        if (sh >= 2) gbits |= ((lost >> (sh - 2)) & 1u) << 1;
        if (sh >= 3 && (lost & ((1u << (sh - 2)) - 1u)) != 0u) gbits |= 1u;
    }
    return u2f(pack_round(0, exp, mant, gbits));
}

i32 __fixsfsi(float a) {
    u32 ua = f2u(a);
    u32 sign = ua >> 31;
    int exp = (int)((ua >> 23) & 0xffu);
    if (exp == 255) return sign ? (i32)0x80000000u : (i32)0x7fffffff;
    if (exp < 127) return 0;
    u32 mant = (ua & 0x7fffffu) | 0x800000u;
    int sh = exp - 127;
    if (sh >= 32) return sign ? (i32)0x80000000u : (i32)0x7fffffff;
    u32 mag = sh >= 24 ? (u32)0 : mant;
    if (sh >= 24) {
        int s = sh - 23;
        if (s >= 9) {
            mag = sign ? 0x80000000u : 0x7fffffffu;
            return (i32)mag;
        }
        mag = mant << s;
    } else {
        mag = mant >> (23 - sh);
    }
    if (sign) {
        if (mag > 0x80000000u) mag = 0x80000000u;
        return (i32)((u32)0 - mag);
    }
    if (mag > 0x7fffffffu) mag = 0x7fffffffu;
    return (i32)mag;
}

/* Compare magnitudes: -1, 0, 1. NaN inputs handled by callers. */
static int cmp(float a, float b) {
    u32 ua = f2u(a), ub = f2u(b);
    u32 ma = ua & 0x7fffffffu, mb = ub & 0x7fffffffu;
    if (ma == 0 && mb == 0) return 0;
    if (ua == ub) return 0;
    int neg = (int)(ua >> 31);
    if (((ua ^ ub) >> 31) != 0) return neg ? -1 : 1;
    int am = ma < mb ? -1 : (ma > mb ? 1 : 0);
    return neg ? -am : am;
}

int __eqsf2(float a, float b) {
    if (is_nan(f2u(a)) || is_nan(f2u(b))) return 1;
    return cmp(a, b) == 0 ? 0 : 1;
}
int __nesf2(float a, float b) { return __eqsf2(a, b); }
int __ltsf2(float a, float b) {
    if (is_nan(f2u(a)) || is_nan(f2u(b))) return 1;
    return cmp(a, b) < 0 ? -1 : 1;
}
int __lesf2(float a, float b) {
    if (is_nan(f2u(a)) || is_nan(f2u(b))) return 1;
    return cmp(a, b) <= 0 ? -1 : 1;
}
int __gtsf2(float a, float b) {
    if (is_nan(f2u(a)) || is_nan(f2u(b))) return -1;
    return cmp(a, b) > 0 ? 1 : -1;
}
int __gesf2(float a, float b) {
    if (is_nan(f2u(a)) || is_nan(f2u(b))) return -1;
    return cmp(a, b) >= 0 ? 1 : -1;
}
int __unordsf2(float a, float b) {
    return (is_nan(f2u(a)) || is_nan(f2u(b))) ? 1 : 0;
}

u32 __fixunssfsi(float a) {
    u32 ua = f2u(a);
    if ((ua >> 31) != 0) return 0;
    int exp = (int)((ua >> 23) & 0xffu);
    if (exp < 127) return 0;
    u32 mant = (ua & 0x7fffffu) | 0x800000u;
    int sh = exp - 127;
    if (sh >= 32) return 0xffffffffu;
    if (sh >= 24) return mant << (sh - 23);
    return mant >> (23 - sh);
}
