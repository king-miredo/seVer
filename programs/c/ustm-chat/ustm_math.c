/* Integer-only expf and sqrtf for the freestanding USTM-1 fixed-point port.
   They read and write IEEE-754 bits with integer arithmetic and a small
   exp2 lookup table, so they avoid the software float routines. */
#include <stdint.h>
#include <stddef.h>

/* round((2^(i/256) - 1) * 32768) for the fractional part of exp2. */
static const uint16_t EXP2_LUT[257] = {
    0, 89, 178, 267, 357, 447, 537, 627, 718, 808, 899, 991, 1082, 1174, 1266, 1358,
    1451, 1544, 1637, 1730, 1823, 1917, 2011, 2106, 2200, 2295, 2390, 2485, 2581, 2677, 2773, 2869,
    2966, 3063, 3160, 3257, 3355, 3453, 3551, 3649, 3748, 3847, 3947, 4046, 4146, 4246, 4346, 4447,
    4548, 4649, 4750, 4852, 4954, 5056, 5159, 5262, 5365, 5468, 5572, 5676, 5780, 5885, 5989, 6095,
    6200, 6306, 6412, 6518, 6624, 6731, 6838, 6946, 7053, 7161, 7269, 7378, 7487, 7596, 7705, 7815,
    7925, 8036, 8146, 8257, 8368, 8480, 8592, 8704, 8816, 8929, 9042, 9155, 9269, 9383, 9497, 9612,
    9727, 9842, 9958, 10073, 10190, 10306, 10423, 10540, 10657, 10775, 10893, 11012, 11130, 11249, 11369, 11488,
    11608, 11729, 11849, 11970, 12091, 12213, 12335, 12457, 12580, 12703, 12826, 12950, 13074, 13198, 13323, 13448,
    13573, 13699, 13825, 13951, 14078, 14205, 14332, 14460, 14588, 14716, 14845, 14974, 15103, 15233, 15363, 15494,
    15625, 15756, 15887, 16019, 16152, 16284, 16417, 16551, 16684, 16818, 16953, 17088, 17223, 17358, 17494, 17631,
    17767, 17904, 18042, 18179, 18317, 18456, 18595, 18734, 18874, 19014, 19154, 19295, 19436, 19578, 19720, 19862,
    20005, 20148, 20291, 20435, 20579, 20724, 20869, 21014, 21160, 21306, 21453, 21600, 21747, 21895, 22043, 22192,
    22341, 22490, 22640, 22790, 22941, 23092, 23244, 23395, 23548, 23700, 23854, 24007, 24161, 24315, 24470, 24625,
    24781, 24937, 25093, 25250, 25408, 25565, 25723, 25882, 26041, 26200, 26360, 26521, 26681, 26843, 27004, 27166,
    27329, 27492, 27655, 27819, 27983, 28148, 28313, 28479, 28645, 28811, 28978, 29146, 29313, 29482, 29651, 29820,
    29989, 30160, 30330, 30501, 30673, 30845, 31017, 31190, 31364, 31538, 31712, 31887, 32062, 32238, 32414, 32591,
    32768
};

static int clz32(uint32_t x) {
    int n = 0;
    if (x == 0u) return 32;
    if ((x & 0xffff0000u) == 0u) { n += 16; x <<= 16; }
    if ((x & 0xff000000u) == 0u) { n += 8; x <<= 8; }
    if ((x & 0xf0000000u) == 0u) { n += 4; x <<= 4; }
    if ((x & 0xc0000000u) == 0u) { n += 2; x <<= 2; }
    if ((x & 0x80000000u) == 0u) n += 1;
    return n;
}

static uint32_t isqrt64(uint64_t n) {
    uint64_t res = 0;
    uint64_t bit = 1ull << 62;
    while (bit > n) bit >>= 2;
    while (bit != 0) {
        if (n >= res + bit) {
            n -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    return (uint32_t)res;
}

float sqrtf(float x) {
    union { float f; uint32_t u; } v;
    v.f = x;
    uint32_t u = v.u;
    if ((u & 0x80000000u) != 0u) return 0.0f;
    if ((u & 0x7fffffffu) == 0u) return 0.0f;
    uint32_t E = (u >> 23) & 0xffu;
    uint32_t frac = u & 0x7fffffu;
    if (E == 255u) return x;
    int e;
    uint32_t M24;
    if (E == 0u) {
        int p = 31 - clz32(frac);
        M24 = frac << (23 - p);
        e = p - 149;
    } else {
        M24 = 0x800000u | frac;
        e = (int)E - 127;
    }
    uint64_t A2 = (uint64_t)M24 << 1;
    if (e & 1) {
        A2 <<= 1;
        e -= 1;
    }
    uint64_t B = A2 << 24;
    uint32_t r4 = isqrt64(B << 4);
    uint32_t sig = (r4 + 4u) >> 3;
    int expfld = 127 + (e >> 1);
    if (sig >= (1u << 24)) {
        sig >>= 1;
        expfld++;
    }
    if (expfld <= 0) return 0.0f;
    if (expfld >= 255) return 3.402823466e+38f;
    v.u = ((uint32_t)expfld << 23) | (sig & 0x7fffffu);
    return v.f;
}

float expf(float x) {
    union { float f; uint32_t u; } v;
    v.f = x;
    uint32_t u = v.u;
    uint32_t sign = u >> 31;
    uint32_t E = (u >> 23) & 0xffu;
    uint32_t frac = u & 0x7fffffu;
    if (E == 255u) {
        if (frac != 0u) return x;
        return sign ? 0.0f : x;
    }
    int64_t xq = 0; /* x in Q16 */
    if (E == 0u) {
        xq = 0;
    } else {
        int e = (int)E - 127;
        if (e > 6) {
            xq = sign ? -89ll * 65536 : 89ll * 65536;
        } else {
            uint32_t sig = 0x800000u | frac;
            int sh = e - 7;
            int64_t mag;
            if (sh >= 0) {
                mag = (int64_t)sig << (sh > 20 ? 20 : sh);
            } else {
                int r = -sh;
                mag = r > 40 ? 0 : (((int64_t)sig + (1ll << (r - 1))) >> r);
            }
            if (mag > 89ll * 65536) mag = 89ll * 65536;
            xq = sign ? -mag : mag;
        }
    }
    if (xq < -87ll * 65536) return 0.0f;
    if (xq > 88ll * 65536) xq = 88ll * 65536;
    int32_t t = (int32_t)((xq * 12102203) >> 23); /* x / ln2, Q16 */
    int k = t >> 16;
    int32_t f = t & 65535;
    int idx = f >> 8;
    int rem = f & 255;
    uint32_t lo = EXP2_LUT[idx];
    uint32_t hi = EXP2_LUT[idx + 1];
    int32_t m = 32768 + (int32_t)lo + (int32_t)(((hi - lo) * (uint32_t)rem) >> 8);
    uint32_t mant;
    int expfld;
    if (m >= 65536) {
        mant = 0;
        expfld = 128 + k;
    } else {
        mant = (uint32_t)(m - 32768) << 8;
        expfld = 127 + k;
    }
    if (expfld <= 0) return 0.0f;
    if (expfld >= 255) return 3.402823466e+38f;
    v.u = ((uint32_t)expfld << 23) | (mant & 0x7fffffu);
    return v.f;
}

float fabsf(float x) {
    union { float f; uint32_t u; } v;
    v.f = x;
    v.u &= 0x7fffffffu;
    return v.f;
}

int strncmp(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        unsigned char ca = (unsigned char)a[i], cb = (unsigned char)b[i];
        if (ca != cb || ca == 0) return (int)ca - (int)cb;
    }
    return 0;
}
