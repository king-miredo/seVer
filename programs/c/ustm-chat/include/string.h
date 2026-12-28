#ifndef USTM_STRING_H
#define USTM_STRING_H
#include <stddef.h>
size_t strlen(const char *text);
int strncmp(const char *a, const char *b, size_t n);
void *memset(void *dst, int value, size_t count);
void *memcpy(void *dst, const void *src, size_t count);
void *memmove(void *dst, const void *src, size_t count);
int memcmp(const void *left, const void *right, size_t count);
#endif
