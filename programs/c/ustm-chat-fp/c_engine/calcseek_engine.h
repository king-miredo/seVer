#ifndef CALCSEEK_ENGINE_H
#define CALCSEEK_ENGINE_H

#include <stddef.h>
#include <stdint.h>
#include "calcseek_weights.h"

/*
 * Zero-malloc, endian-safe, 100% 32-bit-word-accessed CalcSeek-K3-155k state.
 * Fixed-point variant: activations and KDA state use signed Q15 in int32_t.
 * gqa_kv packs two FP16 values (K << 16 | V) in each 32-bit word, as the
 * reference engine does; the attention math converts them to Q15.
 *   1. CalcSeekState core :  7,696 B ( 7.5 KB) - conv ring + logits + meta
 *   2. kda_s buffer       : 24,576 B (24.0 KB) - 6 KDA layers x 4x16x16 Q15
 *   3. gqa_kv buffer      : max_seq * 256 B    - 32 KB @ 128 ctx, 16 KB @ 64 ctx
 */
typedef struct {
    int pos;
    int max_seq;
    uint32_t rng_state;
    int32_t *kda_s;                              /* 6 * 4 * 16 * 16 Q15 values */
    uint32_t *gqa_kv;                            /* 2 * max_seq * 32 u32s */
    int32_t kda_conv[6][3][CS_D_MODEL];          /* 4,608 B Q15 */
    float logits[CS_VOCAB_SIZE];                 /* 3,072 B */
} CalcSeekState;

#define CS_KDA_S_BYTES ((size_t)(6u * CS_N_Q_HEADS * CS_D_HEAD * CS_D_HEAD) * sizeof(int32_t))
#define CS_KV_BYTES(max_seq_val) ((size_t)(max_seq_val) * 2u * (CS_N_KV_HEADS * CS_D_HEAD) * sizeof(uint32_t))

void cs_init(CalcSeekState *st, int32_t *kda_s_buf, uint32_t *gqa_kv_buf, int max_seq, uint32_t seed);
void cs_reset(CalcSeekState *st, uint32_t seed);
void cs_step(CalcSeekState *st, int token_id);

int cs_sample(
    CalcSeekState *st,
    const int *recent_reply,
    int n_recent,
    float temperature,
    float top_p,
    float rep_penalty
);

int cs_argmax(const CalcSeekState *st);
int cs_bpe_encode(const char *text, int *out_ids, int max_ids);
int cs_tok_str(int token_id, char *out_buf, int buf_size);

#endif
