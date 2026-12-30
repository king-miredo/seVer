/* Minimal C library stdlib for the Archaic core. The heap functions come
   from the shared seVer C app runtime. */
#ifndef SVER_ARCHAIC_STDLIB_H
#define SVER_ARCHAIC_STDLIB_H

#include <stddef.h>

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *ptr, size_t size);
void free(void *ptr);
char *getenv(const char *name);
int atoi(const char *text);
long atol(const char *text);

#endif
