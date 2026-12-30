/* Small expf and sqrtf for the freestanding USTM-1 port. */
#include <stdint.h>
#include <stddef.h>

static const float LN2_HI = 0.693145751953125f;
static const float LN2_LO = 1.428606765330187e-06f;

float sqrtf(float x) {
    if (x <= 0.0f) return x == 0.0f ? 0.0f : 0.0f;
    union { float f; uint32_t u; } v;
    v.f = x;
    v.u = (v.u >> 1) + 0x1fc00000u;
    float y = v.f;
    y = 0.5f * (y + x / y);
    y = 0.5f * (y + x / y);
    y = 0.5f * (y + x / y);
    y = 0.5f * (y + x / y);
    y = 0.5f * (y + x / y);
    return y;
}

float expf(float x) {
    if (x < -87.0f) return 0.0f;
    if (x > 88.0f) x = 88.0f;
    int k = (int)(x * 1.4426950408889634f + (x >= 0.0f ? 0.5f : -0.5f));
    float kf = (float)k;
    float r = (x - kf * LN2_HI) - kf * LN2_LO;
    float p = 1.0f / 5040.0f;
    p = 1.0f / 720.0f + r * p;
    p = 1.0f / 120.0f + r * p;
    p = 1.0f / 24.0f + r * p;
    p = 1.0f / 6.0f + r * p;
    p = 0.5f + r * p;
    p = 1.0f + r * p;
    p = 1.0f + r * p;
    union { float f; uint32_t u; } v;
    int e = k + 127;
    if (e <= 0) return 0.0f;
    if (e >= 255) return 3.402823466e+38f;
    v.u = (uint32_t)e << 23;
    return p * v.f;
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
