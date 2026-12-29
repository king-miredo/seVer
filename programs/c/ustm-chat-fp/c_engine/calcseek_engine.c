#include "calcseek_engine.h"
#include <math.h>
#include <string.h>

/* Fixed-point variant. All activations, weights-side values and KDA state
   are signed Q15 in int32_t (1.0 = 32768). GQA KV words pack two Q11 int16
   values (K in the upper half, V in the lower half). The Q15 math avoids the
   software float routines for nearly all of the per-token work. */

/* 2 * E2M1 integer LUT (nibble 0..7 = +, nibble 8..15 = -) */
static const int8_t E2M1_X2[16] = {
    0,  1,  2,  3,  4,  6,  8, 12,
    0, -1, -2, -3, -4, -6, -8,-12
};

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

/* Strictly 32-bit aligned zero & copy helpers (100% safe on SH7305 PRAM0!) */
static void u32_zero(void *dst, size_t n_bytes) {
    volatile uint32_t *p = (volatile uint32_t *)dst;
    size_t n = n_bytes >> 2;
    for (size_t i = 0; i < n; i++) p[i] = 0u;
}

static void u32_copy(void *dst, const void *src, size_t n_bytes) {
    volatile uint32_t *d = (volatile uint32_t *)dst;
    const volatile uint32_t *s = (const volatile uint32_t *)src;
    size_t n = n_bytes >> 2;
    for (size_t i = 0; i < n; i++) d[i] = s[i];
}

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

/* Q15 int32 -> float without software float instructions. */
static float q15_to_f32(int32_t q) {
    union { float f; uint32_t u; } v;
    if (q == 0) { v.u = 0u; return v.f; }
    uint32_t sign = q < 0 ? 0x80000000u : 0u;
    uint32_t mag = q < 0 ? (uint32_t)(-(int64_t)q) : (uint32_t)q;
    int bits = 32 - clz32(mag);
    int exp = 127 + bits - 1 - 15;
    uint32_t sig;
    if (bits <= 24) {
        sig = mag << (24 - bits);
    } else {
        int sh = bits - 24;
        sig = mag >> sh;
        uint32_t rem = mag & ((1u << sh) - 1u);
        uint32_t half = 1u << (sh - 1);
        if (rem > half || (rem == half && (sig & 1u) != 0u)) sig++;
        if (sig == (1u << 24)) { sig >>= 1; exp++; }
    }
    if (exp <= 0) { v.u = sign; return v.f; }
    if (exp >= 255) { v.u = sign | 0x7f800000u; return v.f; }
    v.u = sign | ((uint32_t)exp << 23) | (sig & 0x7fffffu);
    return v.f;
}

/* IEEE-754 FP16 -> Q15 int32 (no float instructions). */
static inline int32_t fp16_to_q15(uint16_t h) {
    int sign = (h >> 15) & 1;
    int e = (h >> 10) & 0x1f;
    int mant = h & 0x3ff;
    int32_t q;
    if (e == 0) {
        if (mant == 0) return 0;
        q = (mant + 256) >> 9;
    } else if (e == 31) {
        q = 0x7fffffff;
    } else {
        int sh = e - 10;
        int32_t sig = 1024 + mant;
        if (sh >= 0) {
            if (sh > 15) q = 0x7fffffff;
            else q = sig << sh;
        } else {
            int r = -sh;
            q = (sig + (1 << (r - 1))) >> r;
        }
    }
    return sign ? -q : q;
}

static inline int32_t qmul(int32_t a, int32_t b) {
    return (int32_t)(((int64_t)a * b + 16384) >> 15);
}

/* exp(x) scaled by 32768, for x in [-10.5, 10.5] (Q15 input). */
static int32_t qexp_q15(int32_t xq) {
    if (xq <= -11 * 32768) return 0;
    if (xq > 10 * 32768) xq = 10 * 32768;
    int32_t t = (int32_t)(((int64_t)xq * 12102203) >> 23); /* x / ln2, Q15 */
    int k = t >> 15;
    int32_t frac = t & 32767;
    int idx = frac >> 7;
    int rem = frac & 127;
    uint32_t lo = EXP2_LUT[idx];
    uint32_t hi = EXP2_LUT[idx + 1];
    int32_t m = 32768 + (int32_t)lo + (int32_t)(((hi - lo) * (uint32_t)rem) >> 7);
    if (k >= 0) {
        if (k >= 16) return 0x7fffffff;
        return (int32_t)((uint32_t)m << k);
    } else {
        int s = -k;
        if (s >= 16) return 0;
        return (m + (1 << (s - 1))) >> s;
    }
}

static inline int32_t q_sigmoid(int32_t xq) {
    if (xq >= 10 * 32768) return 32768;
    if (xq <= -10 * 32768) return 0;
    int32_t e = qexp_q15(-xq);
    uint32_t denom = (uint32_t)(32768 + e);
    return (int32_t)(0x40000000u / denom);
}

static inline int32_t q_silu(int32_t x) {
    return (int32_t)(((int64_t)x * q_sigmoid(x) + 16384) >> 15);
}

/* 1 / sqrt(ss / (2^shift * 2^30)), returned in Q15. ss is the raw sum of
   squared Q15 values (so ss/2^shift = mean * 2^30, and its square root is
   sqrt(mean) * 2^15). The callers use n = 1, 16 or 64, so a shift avoids a
   64-bit division. */
static int32_t q_inv_sqrt(int64_t ss, int shift) {
    uint64_t v = (uint64_t)ss >> shift;
    if (v == 0) v = 1;
    uint32_t sq = isqrt64(v);
    if (sq == 0) return 0x7fffffff;
    return (int32_t)(0x40000000u / sq);
}

/* Per-token symmetric INT8 activation quantization from Q15. */
static int32_t quantize_act_i8(const int32_t *x, int n, int8_t *xq) {
    int32_t amax = 1;
    for (int i = 0; i < n; i++) {
        int32_t a = x[i] < 0 ? -x[i] : x[i];
        if (a > amax) amax = a;
    }
    uint32_t inv = (uint32_t)((127u * 8388608u) / (uint32_t)amax);
    for (int i = 0; i < n; i++) {
        int32_t q;
        if (inv == 0u) {
            q = x[i] > 0 ? 127 : (x[i] < 0 ? -127 : 0);
        } else {
            int64_t v = (int64_t)x[i] * (int64_t)inv;
            q = (int32_t)((v + 4194304) >> 23);
            if (q > 127) q = 127;
            if (q < -127) q = -127;
        }
        xq[i] = (int8_t)q;
    }
    return amax;
}

/* Native W4A8 MXFP4 Matrix-Vector Multiply, output Q15. */
static void mxfp4_matvec(int32_t *out, const int32_t *x, int blk_off, int out_dim, int in_dim) {
    int8_t xq[CS_D_FF];
    int32_t amax = quantize_act_i8(x, in_dim, xq);
    /* S ~= amax * 32768 / 127, so acc * S >> (15 - k) is Q15 output. */
    int64_t S = ((int64_t)amax * 66052 + 128) >> 8;
    int n_blks_per_row = in_dim >> 5;

    int blk = blk_off;
    for (int r = 0; r < out_dim; r++) {
        int64_t row_sum = 0;
        for (int b = 0; b < n_blks_per_row; b++, blk++) {
            const uint8_t *p = cs_mxfp4_nib + (blk << 4);
            const int8_t *xb = xq + (b << 5);
            int32_t acc = 0;
            for (int k = 0; k < 16; k++) {
                uint8_t byte = p[k];
                acc += (int32_t)xb[k * 2]     * (int32_t)E2M1_X2[byte & 0x0Fu];
                acc += (int32_t)xb[k * 2 + 1] * (int32_t)E2M1_X2[byte >> 4];
            }
            int kexp = (int)cs_mxfp4_exp[blk] - 1;
            int sh = 15 - kexp;
            int64_t t = (int64_t)acc * S;
            row_sum += (t + (1ll << (sh - 1))) >> sh;
        }
        out[r] = (int32_t)row_sum;
    }
}

/* Final logits: same matvec but writes float logits directly. */
static void mxfp4_logits(float *out, const int32_t *x, int blk_off, int out_dim, int in_dim) {
    int8_t xq[CS_D_EMB];
    int32_t amax = quantize_act_i8(x, in_dim, xq);
    int64_t S = ((int64_t)amax * 66052 + 128) >> 8;
    int n_blks_per_row = in_dim >> 5;

    int blk = blk_off;
    for (int r = 0; r < out_dim; r++) {
        int64_t row_sum = 0;
        for (int b = 0; b < n_blks_per_row; b++, blk++) {
            const uint8_t *p = cs_mxfp4_nib + (blk << 4);
            const int8_t *xb = xq + (b << 5);
            int32_t acc = 0;
            for (int k = 0; k < 16; k++) {
                uint8_t byte = p[k];
                acc += (int32_t)xb[k * 2]     * (int32_t)E2M1_X2[byte & 0x0Fu];
                acc += (int32_t)xb[k * 2 + 1] * (int32_t)E2M1_X2[byte >> 4];
            }
            int kexp = (int)cs_mxfp4_exp[blk] - 1;
            int sh = 15 - kexp;
            int64_t t = (int64_t)acc * S;
            row_sum += (t + (1ll << (sh - 1))) >> sh;
        }
        out[r] = q15_to_f32((int32_t)row_sum);
    }
}

static void mxfp4_matvec_emb_proj_t(int32_t *out, const int32_t *x) {
    int8_t xq[CS_D_MODEL];
    int32_t amax = quantize_act_i8(x, CS_D_MODEL, xq);
    int64_t S = ((int64_t)amax * 66052 + 128) >> 8;
    int64_t acc[CS_D_EMB];
    for (int j = 0; j < CS_D_EMB; j++) acc[j] = 0;

    for (int r = 0; r < CS_D_MODEL; r++) {
        int blk = BLK_EMB_PROJ + r;
        int kexp = (int)cs_mxfp4_exp[blk] - 1;
        int sh = 15 - kexp;
        int64_t num = (int64_t)xq[r] * S;
        int64_t xs = (num + (1ll << (sh - 1))) >> sh;
        const uint8_t *p = cs_mxfp4_nib + (blk << 4);
        for (int k = 0; k < 16; k++) {
            uint8_t byte = p[k];
            acc[k * 2]     += xs * (int64_t)E2M1_X2[byte & 0x0Fu];
            acc[k * 2 + 1] += xs * (int64_t)E2M1_X2[byte >> 4];
        }
    }
    for (int j = 0; j < CS_D_EMB; j++) out[j] = (int32_t)acc[j];
}

static void mxfp4_embed_lookup(int32_t *out, int token_id) {
    if (token_id < 0 || token_id >= CS_VOCAB_SIZE) token_id = 0;
    int blk = BLK_EMB + token_id;
    int sh = 14 + (int)cs_mxfp4_exp[blk];
    const uint8_t *p = cs_mxfp4_nib + (blk << 4);
    for (int k = 0; k < 16; k++) {
        uint8_t byte = p[k];
        int32_t a = (int32_t)E2M1_X2[byte & 0x0Fu];
        int32_t b = (int32_t)E2M1_X2[byte >> 4];
        if (sh >= 0) {
            out[k * 2]     = a << sh;
            out[k * 2 + 1] = b << sh;
        } else {
            out[k * 2]     = a >> -sh;
            out[k * 2 + 1] = b >> -sh;
        }
    }
}

static void fp16_linear(int32_t *out, const int32_t *x, int w_off, int b_off, int out_dim, int in_dim) {
    for (int r = 0; r < out_dim; r++) {
        int64_t acc = (int64_t)fp16_to_q15(cs_fp16_params[b_off + r]) << 15;
        const uint16_t *wr = cs_fp16_params + w_off + r * in_dim;
        for (int c = 0; c < in_dim; c++) acc += (int64_t)fp16_to_q15(wr[c]) * x[c];
        out[r] = (int32_t)((acc + 16384) >> 15);
    }
}

static void rmsnorm_fp16(int32_t *out, const int32_t *x, int w_off, int n) {
    int64_t ss = 0;
    for (int i = 0; i < n; i++) ss += (int64_t)x[i] * x[i];
    int32_t inv_rms = q_inv_sqrt(ss, n == 64 ? 6 : (n == 16 ? 4 : 0));
    for (int i = 0; i < n; i++) {
        int32_t w = fp16_to_q15(cs_fp16_params[w_off + i]);
        out[i] = qmul(qmul(x[i], inv_rms), w);
    }
}

static void l2_normalize(int32_t *v, int n) {
    int64_t ss = 0;
    for (int i = 0; i < n; i++) ss += (int64_t)v[i] * v[i];
    int32_t inv = q_inv_sqrt(ss, 0);
    for (int i = 0; i < n; i++) v[i] = qmul(v[i], inv);
}

/* Q15 int32 -> IEEE-754 FP16 bits (integer only). */
static inline uint16_t q15_to_fp16(int32_t q) {
    if (q == 0) return 0;
    uint16_t sign = q < 0 ? 0x8000u : 0u;
    uint32_t mag = q < 0 ? (uint32_t)(-(int64_t)q) : (uint32_t)q;
    int bits = 32 - clz32(mag);
    int exp = bits - 1;
    if (exp <= 0) return (uint16_t)(sign | ((mag << 9) & 0x3ffu));
    if (exp >= 31) return (uint16_t)(sign | 0x7bffu);
    uint32_t mant;
    if (bits <= 11) {
        mant = (mag << (11 - bits)) & 0x3ffu;
    } else {
        int sh = bits - 11;
        uint32_t sig = mag >> sh;
        uint32_t rem = mag & ((1u << sh) - 1u);
        uint32_t half = 1u << (sh - 1);
        if (rem > half || (rem == half && (sig & 1u) != 0u)) sig++;
        if (sig == 2048u) { sig = 1024u; exp++; }
        if (exp >= 31) return (uint16_t)(sign | 0x7bffu);
        mant = sig & 0x3ffu;
    }
    return (uint16_t)(sign | ((uint16_t)exp << 10) | (uint16_t)mant);
}

static const int L_WQ[4] = { BLK_L0_WQ, BLK_L1_WQ, BLK_L2_WQ, BLK_L3_WQ };
static const int L_WK[4] = { BLK_L0_WK, BLK_L1_WK, BLK_L2_WK, BLK_L3_WK };
static const int L_WV[4] = { BLK_L0_WV, BLK_L1_WV, BLK_L2_WV, BLK_L3_WV };
static const int L_WO[4] = { BLK_L0_WO, BLK_L1_WO, BLK_L2_WO, BLK_L3_WO };
static const int L_WG[4] = { BLK_L0_WG, BLK_L1_WG, BLK_L2_WG, BLK_L3_WG };
static const int L_WU[4] = { BLK_L0_WU, BLK_L1_WU, BLK_L2_WU, BLK_L3_WU };
static const int L_WD[4] = { BLK_L0_WD, BLK_L1_WD, BLK_L2_WD, BLK_L3_WD };

static const int KDA_CONV_W[3] = { FP16_L0_CONV_W, FP16_L1_CONV_W, FP16_L2_CONV_W };
static const int KDA_CONV_B[3] = { FP16_L0_CONV_B, FP16_L1_CONV_B, FP16_L2_CONV_B };
static const int KDA_ABG_W[3]  = { FP16_L0_ABG_W,  FP16_L1_ABG_W,  FP16_L2_ABG_W  };
static const int KDA_ABG_B[3]  = { FP16_L0_ABG_B,  FP16_L1_ABG_B,  FP16_L2_ABG_B  };

static const int P_NORM1[8] = { FP16_P0_NORM1, FP16_P1_NORM1, FP16_P2_NORM1, FP16_P3_NORM1, FP16_P4_NORM1, FP16_P5_NORM1, FP16_P6_NORM1, FP16_P7_NORM1 };
static const int P_NORM2[8] = { FP16_P0_NORM2, FP16_P1_NORM2, FP16_P2_NORM2, FP16_P3_NORM2, FP16_P4_NORM2, FP16_P5_NORM2, FP16_P6_NORM2, FP16_P7_NORM2 };
static const int P_QNORM[8] = { FP16_P0_QNORM, FP16_P1_QNORM, FP16_P2_QNORM, FP16_P3_QNORM, FP16_P4_QNORM, FP16_P5_QNORM, FP16_P6_QNORM, FP16_P7_QNORM };
static const int P_KNORM[8] = { FP16_P0_KNORM, FP16_P1_KNORM, FP16_P2_KNORM, FP16_P3_KNORM, FP16_P4_KNORM, FP16_P5_KNORM, FP16_P6_KNORM, FP16_P7_KNORM };
static const int P_LOOPB[8] = { FP16_P0_LOOPB, FP16_P1_LOOPB, FP16_P2_LOOPB, FP16_P3_LOOPB, FP16_P4_LOOPB, FP16_P5_LOOPB, FP16_P6_LOOPB, FP16_P7_LOOPB };
static const int P_ARESQ[8] = { FP16_P0_ARESQ, FP16_P1_ARESQ, FP16_P2_ARESQ, FP16_P3_ARESQ, FP16_P4_ARESQ, FP16_P5_ARESQ, FP16_P6_ARESQ, FP16_P7_ARESQ };
static const int P_MHC[8]   = { FP16_P0_MHC,   FP16_P1_MHC,   FP16_P2_MHC,   FP16_P3_MHC,   FP16_P4_MHC,   FP16_P5_MHC,   FP16_P6_MHC,   FP16_P7_MHC   };

void cs_init(CalcSeekState *st, int32_t *kda_s_buf, uint32_t *gqa_kv_buf, int max_seq, uint32_t seed) {
    if (max_seq > CS_MAX_SEQ) max_seq = CS_MAX_SEQ;
    if (max_seq < 16) max_seq = 16;
    st->kda_s = kda_s_buf;
    st->gqa_kv = gqa_kv_buf;
    st->max_seq = max_seq;
    cs_reset(st, seed);
}

void cs_reset(CalcSeekState *st, uint32_t seed) {
    st->pos = 0;
    st->rng_state = seed ? seed : 0x12345678u;
    if (st->kda_s) u32_zero(st->kda_s, CS_KDA_S_BYTES);
    u32_zero(st->kda_conv, sizeof(st->kda_conv));
    u32_zero(st->logits, sizeof(st->logits));
    if (st->gqa_kv && st->max_seq > 0) {
        u32_zero(st->gqa_kv, CS_KV_BYTES(st->max_seq));
    }
}

void cs_step(CalcSeekState *st, int token_id) {
    int32_t e[CS_D_EMB];
    int32_t x[CS_D_MODEL];
    int32_t s0[CS_D_MODEL], s1[CS_D_MODEL];
    int32_t history[CS_N_LAYERS + 1][CS_D_MODEL];

    mxfp4_embed_lookup(e, token_id);
    mxfp4_matvec(x, e, BLK_EMB_PROJ, CS_D_MODEL, CS_D_EMB);

    memcpy(s0, x, sizeof(x));
    memcpy(s1, x, sizeof(x));
    memcpy(history[0], x, sizeof(x));

    int kda_idx = 0;
    int gqa_idx = 0;
    const int kv_stride = CS_N_KV_HEADS * CS_D_HEAD; /* 32 */
    const int max_seq = st->max_seq;

    for (int pass = 0; pass < CS_N_LAYERS; pass++) {
        int li = pass % CS_N_UNIQUE;
        int is_kda = (li < 3);

        /* 2a. mHC 2-stream mixing */
        int32_t p_mix = q_sigmoid(fp16_to_q15(cs_fp16_params[P_MHC[pass] + 0]));
        int32_t in0 = fp16_to_q15(cs_fp16_params[P_MHC[pass] + 1]);
        int32_t in1 = fp16_to_q15(cs_fp16_params[P_MHC[pass] + 2]);
        int32_t max_in = in0 > in1 ? in0 : in1;
        int32_t e0 = qexp_q15(in0 - max_in);
        int32_t e1 = qexp_q15(in1 - max_in);
        int32_t sum_e = e0 + e1;
        int32_t w_in0 = (e0 << 15) / sum_e;
        int32_t w_in1 = (e1 << 15) / sum_e;
        int32_t p_other = 32768 - p_mix;

        int32_t h_stream[CS_D_MODEL];
        for (int c = 0; c < CS_D_MODEL; c++) {
            int32_t ns0 = (int32_t)(((int64_t)p_mix * s0[c] + (int64_t)p_other * s1[c] + 16384) >> 15);
            int32_t ns1 = (int32_t)(((int64_t)p_other * s0[c] + (int64_t)p_mix * s1[c] + 16384) >> 15);
            s0[c] = ns0;
            s1[c] = ns1;
            h_stream[c] = (int32_t)(((int64_t)w_in0 * ns0 + (int64_t)w_in1 * ns1 + 16384) >> 15);
        }

        /* 2b. AttnRes over depth history[0..pass] */
        int n_hist = pass + 1;
        int32_t ares_q[CS_D_MODEL];
        for (int c = 0; c < CS_D_MODEL; c++) ares_q[c] = fp16_to_q15(cs_fp16_params[P_ARESQ[pass] + c]);

        int32_t scores[CS_N_LAYERS + 1];
        int32_t max_sc = -0x7fffffff;
        for (int k = 0; k < n_hist; k++) {
            int64_t dot = 0;
            for (int c = 0; c < CS_D_MODEL; c++) dot += (int64_t)history[k][c] * ares_q[c];
            int32_t sc = (int32_t)((dot + (1ll << 17)) >> 18); /* Q30 * 0.125 -> Q15 */
            scores[k] = sc;
            if (sc > max_sc) max_sc = sc;
        }
        int32_t sum_w = 0;
        for (int k = 0; k < n_hist; k++) {
            scores[k] = qexp_q15(scores[k] - max_sc);
            sum_w += scores[k];
        }
        int32_t inv_sw = (int32_t)(0x40000000u / (uint32_t)sum_w);
        int32_t w_hist[CS_N_LAYERS + 1];
        for (int k = 0; k < n_hist; k++) w_hist[k] = qmul(scores[k], inv_sw);

        int32_t h_in[CS_D_MODEL];
        for (int c = 0; c < CS_D_MODEL; c++) {
            int64_t acc = 0;
            for (int k = 0; k < n_hist; k++) acc += (int64_t)w_hist[k] * history[k][c];
            int32_t acc_q = (int32_t)((acc + 16384) >> 15);
            int32_t lb = fp16_to_q15(cs_fp16_params[P_LOOPB[pass] + c]);
            h_in[c] = (int32_t)(((int64_t)h_stream[c] + acc_q + 1) >> 1) + lb;
        }

        /* 2c. Attention Sub-block */
        int32_t h_norm1[CS_D_MODEL];
        rmsnorm_fp16(h_norm1, h_in, P_NORM1[pass], CS_D_MODEL);
        int32_t attn_out[CS_D_MODEL];

        if (is_kda) {
            int32_t h_conv[CS_D_MODEL];
            int cw = KDA_CONV_W[li];
            int cb = KDA_CONV_B[li];
            for (int c = 0; c < CS_D_MODEL; c++) {
                int64_t acc = (int64_t)fp16_to_q15(cs_fp16_params[cb + c]) << 15;
                acc += (int64_t)h_norm1[c] * fp16_to_q15(cs_fp16_params[cw + 0 * CS_D_MODEL + c]);
                acc += (int64_t)st->kda_conv[kda_idx][0][c] * fp16_to_q15(cs_fp16_params[cw + 1 * CS_D_MODEL + c]);
                acc += (int64_t)st->kda_conv[kda_idx][1][c] * fp16_to_q15(cs_fp16_params[cw + 2 * CS_D_MODEL + c]);
                acc += (int64_t)st->kda_conv[kda_idx][2][c] * fp16_to_q15(cs_fp16_params[cw + 3 * CS_D_MODEL + c]);
                int32_t val = (int32_t)((acc + 16384) >> 15);
                h_conv[c] = q_silu(val);
            }
            /* 32-bit safe ring shift */
            u32_copy(st->kda_conv[kda_idx][2], st->kda_conv[kda_idx][1], sizeof(h_norm1));
            u32_copy(st->kda_conv[kda_idx][1], st->kda_conv[kda_idx][0], sizeof(h_norm1));
            u32_copy(st->kda_conv[kda_idx][0], h_norm1, sizeof(h_norm1));

            int32_t q[CS_D_MODEL], k_kv[CS_N_KV_HEADS * CS_D_HEAD], v_kv[CS_N_KV_HEADS * CS_D_HEAD];
            mxfp4_matvec(q,    h_conv,  L_WQ[li], CS_D_MODEL, CS_D_MODEL);
            mxfp4_matvec(k_kv, h_conv,  L_WK[li], kv_stride, CS_D_MODEL);
            mxfp4_matvec(v_kv, h_norm1, L_WV[li], kv_stride, CS_D_MODEL);

            for (int h = 0; h < CS_N_Q_HEADS; h++) {
                rmsnorm_fp16(q + h * CS_D_HEAD, q + h * CS_D_HEAD, P_QNORM[pass], CS_D_HEAD);
                l2_normalize(q + h * CS_D_HEAD, CS_D_HEAD);
            }
            for (int kh = 0; kh < CS_N_KV_HEADS; kh++) {
                rmsnorm_fp16(k_kv + kh * CS_D_HEAD, k_kv + kh * CS_D_HEAD, P_KNORM[pass], CS_D_HEAD);
                l2_normalize(k_kv + kh * CS_D_HEAD, CS_D_HEAD);
            }

            int32_t abg[CS_N_Q_HEADS * 3];
            fp16_linear(abg, h_norm1, KDA_ABG_W[li], KDA_ABG_B[li], CS_N_Q_HEADS * 3, CS_D_MODEL);

            int32_t y_cat[CS_D_MODEL];
            for (int h = 0; h < CS_N_Q_HEADS; h++) {
                int kh = h >> 1;
                const int32_t *qh = q + h * CS_D_HEAD;
                const int32_t *khv = k_kv + kh * CS_D_HEAD;
                const int32_t *vhv = v_kv + kh * CS_D_HEAD;
                int32_t alpha = q_sigmoid(abg[h * 3 + 0]);
                if (alpha < 3) alpha = 3;
                int32_t beta  = q_sigmoid(abg[h * 3 + 1]);
                int32_t gate  = q_sigmoid(abg[h * 3 + 2]);

                int32_t *S = st->kda_s + ((size_t)(kda_idx * CS_N_Q_HEADS + h) * CS_D_HEAD * CS_D_HEAD);
                int64_t pred_raw[CS_D_HEAD];
                for (int j = 0; j < CS_D_HEAD; j++) pred_raw[j] = 0;

                for (int i = 0; i < CS_D_HEAD; i++) {
                    int32_t ki = khv[i];
                    int32_t *Si = S + i * CS_D_HEAD;
                    for (int j = 0; j < CS_D_HEAD; j++) {
                        int32_t sij = (int32_t)(((int64_t)Si[j] * alpha + 16384) >> 15);
                        Si[j] = sij;
                        pred_raw[j] += (int64_t)ki * sij;
                    }
                }
                int32_t delta_v[CS_D_HEAD];
                for (int j = 0; j < CS_D_HEAD; j++) {
                    int32_t pred = (int32_t)((pred_raw[j] + 16384) >> 15);
                    int32_t dv = vhv[j] - pred;
                    delta_v[j] = (int32_t)(((int64_t)beta * dv + 16384) >> 15);
                }

                int64_t o_raw[CS_D_HEAD];
                for (int j = 0; j < CS_D_HEAD; j++) o_raw[j] = 0;

                for (int i = 0; i < CS_D_HEAD; i++) {
                    int32_t ki = khv[i], qi = qh[i];
                    int32_t *Si = S + i * CS_D_HEAD;
                    for (int j = 0; j < CS_D_HEAD; j++) {
                        int32_t sij = Si[j] + (int32_t)(((int64_t)ki * delta_v[j] + 16384) >> 15);
                        Si[j] = sij;
                        o_raw[j] += (int64_t)qi * sij;
                    }
                }
                for (int j = 0; j < CS_D_HEAD; j++) {
                    int32_t oh = (int32_t)((o_raw[j] + 16384) >> 15);
                    y_cat[h * CS_D_HEAD + j] = (int32_t)(((int64_t)oh * gate + 16384) >> 15);
                }
            }
            mxfp4_matvec(attn_out, y_cat, L_WO[li], CS_D_MODEL, CS_D_MODEL);
            kda_idx++;
        } else {
            /* Gated GQA with 32-bit packed FP16 (K<<16 | V) cache */
            int32_t q[CS_D_MODEL], k_kv[CS_N_KV_HEADS * CS_D_HEAD], v_kv[CS_N_KV_HEADS * CS_D_HEAD];
            mxfp4_matvec(q,    h_norm1, L_WQ[li], CS_D_MODEL, CS_D_MODEL);
            mxfp4_matvec(k_kv, h_norm1, L_WK[li], kv_stride, CS_D_MODEL);
            mxfp4_matvec(v_kv, h_norm1, L_WV[li], kv_stride, CS_D_MODEL);

            for (int h = 0; h < CS_N_Q_HEADS; h++) {
                rmsnorm_fp16(q + h * CS_D_HEAD, q + h * CS_D_HEAD, P_QNORM[pass], CS_D_HEAD);
            }
            for (int kh = 0; kh < CS_N_KV_HEADS; kh++) {
                rmsnorm_fp16(k_kv + kh * CS_D_HEAD, k_kv + kh * CS_D_HEAD, P_KNORM[pass], CS_D_HEAD);
            }

            uint32_t *layer_kv = st->gqa_kv + (size_t)gqa_idx * (size_t)max_seq * (size_t)kv_stride;
            int cur_pos = st->pos;
            if (cur_pos >= max_seq) {
                cur_pos = max_seq - 1;
                u32_copy(layer_kv, layer_kv + kv_stride, (size_t)(max_seq - 1) * (size_t)kv_stride * sizeof(uint32_t));
            }
            uint32_t *dst_kv = layer_kv + (size_t)cur_pos * (size_t)kv_stride;
            for (int i = 0; i < kv_stride; i++) {
                uint32_t kq = q15_to_fp16(k_kv[i]);
                uint32_t vq = q15_to_fp16(v_kv[i]);
                dst_kv[i] = (kq << 16) | vq;
            }
            int seq_len = cur_pos + 1;

            int32_t g_logits[CS_N_Q_HEADS];
            fp16_linear(g_logits, h_norm1, FP16_L3_GATE_W, FP16_L3_GATE_B, CS_N_Q_HEADS, CS_D_MODEL);

            int32_t y_cat[CS_D_MODEL];
            int32_t attn_scores[CS_MAX_SEQ];

            for (int h = 0; h < CS_N_Q_HEADS; h++) {
                int kh = h >> 1;
                const int32_t *qh = q + h * CS_D_HEAD;
                int32_t max_a = -0x7fffffff;
                for (int t = 0; t < seq_len; t++) {
                    const uint32_t *kvt = layer_kv + (size_t)t * (size_t)kv_stride + kh * CS_D_HEAD;
                    int64_t dot = 0;
                    for (int d = 0; d < CS_D_HEAD; d++) {
                        int32_t kv = fp16_to_q15((uint16_t)(kvt[d] >> 16));
                        dot += (int64_t)qh[d] * kv;
                    }
                    int32_t sc = (int32_t)((dot + (1ll << 16)) >> 17); /* Q30 * 0.25 -> Q15 */
                    attn_scores[t] = sc;
                    if (sc > max_a) max_a = sc;
                }
                int32_t sum_a = 0;
                for (int t = 0; t < seq_len; t++) {
                    attn_scores[t] = qexp_q15(attn_scores[t] - max_a);
                    sum_a += attn_scores[t];
                }
                int32_t inv_sa = (int32_t)(0x40000000u / (uint32_t)sum_a);
                int32_t gate = q_sigmoid(g_logits[h]);

                int64_t oh_raw[CS_D_HEAD];
                for (int d = 0; d < CS_D_HEAD; d++) oh_raw[d] = 0;
                for (int t = 0; t < seq_len; t++) {
                    int32_t wt = qmul(attn_scores[t], inv_sa);
                    const uint32_t *kvt = layer_kv + (size_t)t * (size_t)kv_stride + kh * CS_D_HEAD;
                    for (int d = 0; d < CS_D_HEAD; d++) {
                        int32_t vv = fp16_to_q15((uint16_t)(kvt[d] & 0xFFFFu));
                        oh_raw[d] += (int64_t)wt * vv;
                    }
                }
                for (int d = 0; d < CS_D_HEAD; d++) {
                    int32_t oh = (int32_t)((oh_raw[d] + 16384) >> 15);
                    y_cat[h * CS_D_HEAD + d] = (int32_t)(((int64_t)oh * gate + 16384) >> 15);
                }
            }
            mxfp4_matvec(attn_out, y_cat, L_WO[li], CS_D_MODEL, CS_D_MODEL);
            gqa_idx++;
        }

        /* 2d. Clamped SwiGLU FFN */
        int32_t h_mid[CS_D_MODEL], h_norm2[CS_D_MODEL];
        for (int c = 0; c < CS_D_MODEL; c++) h_mid[c] = h_in[c] + attn_out[c];
        rmsnorm_fp16(h_norm2, h_mid, P_NORM2[pass], CS_D_MODEL);

        int32_t fg[CS_D_FF], fu[CS_D_FF], ffn_out[CS_D_MODEL];
        mxfp4_matvec(fg, h_norm2, L_WG[li], CS_D_FF, CS_D_MODEL);
        mxfp4_matvec(fu, h_norm2, L_WU[li], CS_D_FF, CS_D_MODEL);
        const int32_t clamp6 = 6 * 32768;
        for (int j = 0; j < CS_D_FF; j++) {
            int32_t g_in = fg[j];
            int32_t u_in = fu[j];
            if (g_in > clamp6) g_in = clamp6;
            if (g_in < -clamp6) g_in = -clamp6;
            if (u_in > clamp6) u_in = clamp6;
            if (u_in < -clamp6) u_in = -clamp6;
            int32_t g_c = q_silu(g_in);
            fg[j] = (int32_t)(((int64_t)g_c * u_in + 16384) >> 15);
        }
        mxfp4_matvec(ffn_out, fg, L_WD[li], CS_D_MODEL, CS_D_FF);

        /* 2e. mHC Writeback */
        int32_t wout0 = q_sigmoid(fp16_to_q15(cs_fp16_params[P_MHC[pass] + 3])) * 2;
        int32_t wout1 = q_sigmoid(fp16_to_q15(cs_fp16_params[P_MHC[pass] + 4])) * 2;
        for (int c = 0; c < CS_D_MODEL; c++) {
            int32_t delta = attn_out[c] + ffn_out[c];
            s0[c] += (int32_t)(((int64_t)wout0 * delta + 16384) >> 15);
            s1[c] += (int32_t)(((int64_t)wout1 * delta + 16384) >> 15);
            history[pass + 1][c] = (s0[c] + s1[c] + 1) >> 1;
        }
    }

    int32_t out_vec[CS_D_MODEL], out_norm[CS_D_MODEL], h_emb[CS_D_EMB];
    for (int c = 0; c < CS_D_MODEL; c++) out_vec[c] = (s0[c] + s1[c] + 1) >> 1;
    rmsnorm_fp16(out_norm, out_vec, FP16_FINAL_NORM, CS_D_MODEL);
    mxfp4_matvec_emb_proj_t(h_emb, out_norm);
    mxfp4_logits(st->logits, h_emb, BLK_EMB, CS_VOCAB_SIZE, CS_D_EMB);

    if (st->pos < max_seq) st->pos++;
}

int cs_argmax(const CalcSeekState *st) {
    int best = 0;
    float best_v = st->logits[0];
    for (int i = 1; i < CS_VOCAB_SIZE; i++) {
        if (st->logits[i] > best_v) { best_v = st->logits[i]; best = i; }
    }
    return best;
}

static uint32_t xorshift32(uint32_t *state) {
    uint32_t x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    return x;
}

int cs_sample(
    CalcSeekState *st,
    const int *recent_reply,
    int n_recent,
    float temperature,
    float top_p,
    float rep_penalty
) {
    float l[CS_VOCAB_SIZE];
    u32_copy(l, st->logits, sizeof(l));

    l[CS_TOK_PAD] = -1e30f;
    l[CS_TOK_BOS] = -1e30f;
    l[5]          = -1e30f;

    if (rep_penalty > 1.0f && recent_reply && n_recent > 0) {
        int start = n_recent > 24 ? n_recent - 24 : 0;
        uint8_t seen[CS_VOCAB_SIZE];
        memset(seen, 0, sizeof(seen));
        for (int i = start; i < n_recent; i++) {
            int tid = recent_reply[i];
            if (tid >= 0 && tid < CS_VOCAB_SIZE && !seen[tid]) {
                seen[tid] = 1;
                l[tid] = (l[tid] > 0.0f) ? (l[tid] / rep_penalty) : (l[tid] * rep_penalty);
            }
        }
    }

    if (temperature < 1e-3f) {
        int best = 0;
        for (int i = 1; i < CS_VOCAB_SIZE; i++) if (l[i] > l[best]) best = i;
        return best;
    }

    float max_l = -1e30f;
    float inv_t = 1.0f / temperature;
    for (int i = 0; i < CS_VOCAB_SIZE; i++) {
        l[i] *= inv_t;
        if (l[i] > max_l) max_l = l[i];
    }
    float sum_p = 0.0f;
    for (int i = 0; i < CS_VOCAB_SIZE; i++) {
        l[i] = expf(l[i] - max_l);
        sum_p += l[i];
    }
    float inv_sp = 1.0f / sum_p;
    for (int i = 0; i < CS_VOCAB_SIZE; i++) l[i] *= inv_sp;

    int top_idx[32];
    float top_val[32];
    int n_top = 0;
    for (int i = 0; i < CS_VOCAB_SIZE; i++) {
        float p = l[i];
        if (n_top < 32 || p > top_val[n_top - 1]) {
            int pos = n_top < 32 ? n_top++ : 31;
            while (pos > 0 && p > top_val[pos - 1]) {
                top_val[pos] = top_val[pos - 1];
                top_idx[pos] = top_idx[pos - 1];
                pos--;
            }
            top_val[pos] = p;
            top_idx[pos] = i;
        }
    }

    float cum = 0.0f;
    int keep = 0;
    for (int i = 0; i < n_top; i++) {
        keep = i + 1;
        cum += top_val[i];
        if (cum >= top_p) break;
    }

    uint32_t rng = st->rng_state;
    float r = ((float)(xorshift32(&rng) & 0xFFFFFFu) / 16777216.0f) * cum;
    st->rng_state = rng;
    float acc = 0.0f;
    for (int i = 0; i < keep; i++) {
        acc += top_val[i];
        if (r <= acc) return top_idx[i];
    }
    return top_idx[keep - 1];
}

/* --- Exact ByteLevel BPE-768 Tokenizer (ASCII) --- */
static int is_ascii_alpha(char c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'); }
static int is_ascii_digit(char c) { return (c >= '0' && c <= '9'); }
static int is_ascii_space(char c) { return c == ' ' || c == '\t' || c == '\n' || c == '\r'; }

static int bpe_encode_chunk(const char *s, int len, int *out_ids, int max_ids) {
    int ids[128];
    int n = 0;
    for (int i = 0; i < len && n < 128; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c < 128 && cs_byte_to_tok[c] >= 0) ids[n++] = cs_byte_to_tok[c];
    }
    while (n >= 2) {
        int best_rank = CS_N_MERGES;
        int best_pos = -1;
        int best_merged = -1;
        for (int i = 0; i < n - 1; i++) {
            int a = ids[i], b = ids[i + 1];
            for (int r = 0; r < best_rank; r++) {
                if ((int)cs_bpe_merges[r * 3] == a && (int)cs_bpe_merges[r * 3 + 1] == b) {
                    best_rank = r;
                    best_pos = i;
                    best_merged = (int)cs_bpe_merges[r * 3 + 2];
                    break;
                }
            }
        }
        if (best_pos < 0) break;
        ids[best_pos] = best_merged;
        for (int i = best_pos + 1; i < n - 1; i++) ids[i] = ids[i + 1];
        n--;
    }
    int wrote = n < max_ids ? n : max_ids;
    for (int i = 0; i < wrote; i++) out_ids[i] = ids[i];
    return wrote;
}

int cs_bpe_encode(const char *text, int *out_ids, int max_ids) {
    int n_out = 0;
    int len = (int)strlen(text);
    int i = 0;
    while (i < len && n_out < max_ids) {
        if (text[i] == '<' && i + 4 < len && text[i + 1] == '|') {
            if (strncmp(text + i, "<|u|>", 5) == 0) { out_ids[n_out++] = CS_TOK_USER; i += 5; continue; }
            if (strncmp(text + i, "<|a|>", 5) == 0) { out_ids[n_out++] = CS_TOK_ASST; i += 5; continue; }
            if (strncmp(text + i, "<|e|>", 5) == 0) { out_ids[n_out++] = CS_TOK_EOS;  i += 5; continue; }
        }
        if (text[i] == '\'' && i + 1 < len) {
            char c1 = text[i + 1];
            char c2 = (i + 2 < len) ? text[i + 2] : 0;
            int clen = 0;
            if (c1 == 's' || c1 == 't' || c1 == 'm' || c1 == 'd') clen = 2;
            else if ((c1 == 'r' && c2 == 'e') || (c1 == 'v' && c2 == 'e') || (c1 == 'l' && c2 == 'l')) clen = 3;
            if (clen > 0) {
                n_out += bpe_encode_chunk(text + i, clen, out_ids + n_out, max_ids - n_out);
                i += clen;
                continue;
            }
        }
        int start = i;
        if (text[i] == ' ' && i + 1 < len && !is_ascii_space(text[i + 1])) i++;
        if (i < len && is_ascii_alpha(text[i])) {
            while (i < len && is_ascii_alpha(text[i])) i++;
        } else if (i < len && is_ascii_digit(text[i])) {
            while (i < len && is_ascii_digit(text[i])) i++;
        } else if (i < len && !is_ascii_space(text[i])) {
            while (i < len && !is_ascii_alpha(text[i]) && !is_ascii_digit(text[i]) && !is_ascii_space(text[i])) {
                if (i > start && text[i] == '<' && i + 1 < len && text[i + 1] == '|') break;
                i++;
            }
        } else {
            while (i < len && is_ascii_space(text[i])) i++;
            if (i < len && i - start > 1 && text[i - 1] == ' ') i--;
        }
        n_out += bpe_encode_chunk(text + start, i - start, out_ids + n_out, max_ids - n_out);
    }
    return n_out;
}

int cs_tok_str(int token_id, char *out_buf, int buf_size) {
    if (token_id < 0 || token_id >= CS_VOCAB_SIZE || buf_size <= 0) return 0;
    int len = (int)cs_vocab_len[token_id];
    int off = (int)cs_vocab_off[token_id];
    if (len >= buf_size) len = buf_size - 1;
    memcpy(out_buf, cs_vocab_blob + off, (size_t)len);
    out_buf[len] = '\0';
    return len;
}
