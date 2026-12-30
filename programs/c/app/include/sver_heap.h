/* Standard C heap functions for C desktop apps, built on the memory syscalls. */
#ifndef SVER_HEAP_H
#define SVER_HEAP_H

#include <stddef.h>

/* Allocate size bytes. Returns NULL on out-of-memory. */
void *malloc(size_t size);
/* Allocate count zeroed elements of size bytes. Returns NULL on overflow or
   out-of-memory. */
void *calloc(size_t count, size_t size);
/* Change the size of an allocation. Returns the old block when it fits, a new
   block when it grows, or NULL on out-of-memory (the old block stays valid). */
void *realloc(void *ptr, size_t size);
/* Free an allocation from malloc, calloc or realloc. NULL is ignored. */
void free(void *ptr);

#endif
