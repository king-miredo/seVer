/* seVer C app support: sver_cstr, the memory routines the compiler may call
   and the small-block heap allocator over the memory syscalls. */

#include "sver_syscall.h"
#include "sver_mem.h"
#include "sver_heap.h"

size_t strlen(const char *text) {
    size_t len = 0;
    while (text[len] != '\0') {
        len++;
    }
    return len;
}

sver_str sver_cstr(const char *text) {
    sver_str result;
    result.ptr = text;
    result.len = (uint32_t)strlen(text);
    return result;
}

void *memset(void *dst, int value, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    while (count > 0) {
        *out = (uint8_t)value;
        out++;
        count--;
    }
    return dst;
}

void *memcpy(void *dst, const void *src, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    const uint8_t *in = (const uint8_t *)src;
    while (count > 0) {
        *out = *in;
        out++;
        in++;
        count--;
    }
    return dst;
}

void *memmove(void *dst, const void *src, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    const uint8_t *in = (const uint8_t *)src;
    if (out < in) {
        while (count > 0) {
            *out = *in;
            out++;
            in++;
            count--;
        }
    } else if (out > in) {
        out += count;
        in += count;
        while (count > 0) {
            out--;
            in--;
            *out = *in;
            count--;
        }
    }
    return dst;
}

int memcmp(const void *left, const void *right, size_t count) {
    const uint8_t *a = (const uint8_t *)left;
    const uint8_t *b = (const uint8_t *)right;
    while (count > 0) {
        if (*a != *b) {
            return (int)*a - (int)*b;
        }
        a++;
        b++;
        count--;
    }
    return 0;
}

/* Heap allocator: blocks are kept in address order in one doubly linked list.
   Blocks split on allocation and merge with free neighbours on free. */

#define HEAP_ALIGN 16u

#define HEAP_BLOCK_HEADER ((uint32_t)sizeof(heap_block))

typedef struct heap_block {
    uint32_t size;
    uint32_t used;
    struct heap_block *next;
    struct heap_block *prev;
} heap_block;

static heap_block *heap_first;
static heap_block *heap_last;
static uint32_t heap_arena_size;
static int heap_ready;

static uint32_t heap_align(uint32_t size) {
    return (size + (HEAP_ALIGN - 1u)) & ~(HEAP_ALIGN - 1u);
}

/* Read the heap size from the kernel and keep the block list in step with
   direct syscall changes. Returns 0 when the heap is not usable, for example
   when the app shrank it under live blocks. */
static int heap_sync(void) {
    uint32_t size = sver_mem_get_size();
    if (sver_is_error(size)) {
        return 0;
    }
    if (size == heap_arena_size && heap_ready) {
        return 1;
    }
    if (size == 0u) {
        heap_first = NULL;
        heap_last = NULL;
        heap_arena_size = 0u;
        heap_ready = 0;
        return 1;
    }
    if (!heap_ready) {
        if (size <= HEAP_BLOCK_HEADER) {
            return 0;
        }
        heap_block *first = (heap_block *)(uintptr_t)SVER_USER_HEAP_BASE;
        first->size = size - HEAP_BLOCK_HEADER;
        first->used = 0u;
        first->next = NULL;
        first->prev = NULL;
        heap_first = first;
        heap_last = first;
        heap_arena_size = size;
        heap_ready = 1;
        return 1;
    }
    if (size > heap_arena_size) {
        uint32_t extra = size - heap_arena_size;
        if (heap_last != NULL && !heap_last->used) {
            heap_last->size += extra;
        } else {
            heap_block *block =
                (heap_block *)(uintptr_t)(SVER_USER_HEAP_BASE + heap_arena_size);
            block->size = extra - HEAP_BLOCK_HEADER;
            block->used = 0u;
            block->next = NULL;
            block->prev = heap_last;
            if (heap_last != NULL) {
                heap_last->next = block;
            } else {
                heap_first = block;
            }
            heap_last = block;
        }
        heap_arena_size = size;
        return 1;
    }
    /* The app shrank the heap directly. Rebuild only when every block is free. */
    heap_block *block = heap_first;
    while (block != NULL) {
        if (block->used) {
            return 0;
        }
        block = block->next;
    }
    heap_first = NULL;
    heap_last = NULL;
    heap_arena_size = 0u;
    heap_ready = 0;
    return heap_sync();
}

/* Split `block` to `need` bytes when the remaining space can hold a block. */
static void heap_split(heap_block *block, uint32_t need) {
    if (block->size < need + HEAP_BLOCK_HEADER + HEAP_ALIGN) {
        return;
    }
    heap_block *rest =
        (heap_block *)(uintptr_t)((uint8_t *)block + HEAP_BLOCK_HEADER + need);
    rest->size = block->size - need - HEAP_BLOCK_HEADER;
    rest->used = 0u;
    rest->next = block->next;
    rest->prev = block;
    if (block->next != NULL) {
        block->next->prev = rest;
    } else {
        heap_last = rest;
    }
    block->next = rest;
    block->size = need;
}

static void *heap_take(heap_block *block, uint32_t need) {
    heap_split(block, need);
    block->used = 1u;
    return (void *)((uint8_t *)block + HEAP_BLOCK_HEADER);
}

void *malloc(size_t size) {
    if (size == 0u || size > (size_t)0xfffffff0u) {
        return NULL;
    }
    uint32_t need = heap_align((uint32_t)size);
    if (need < (uint32_t)size || !heap_sync()) {
        return NULL;
    }
    heap_block *block = heap_first;
    while (block != NULL) {
        if (!block->used && block->size >= need) {
            return heap_take(block, need);
        }
        block = block->next;
    }
    uint32_t current = heap_arena_size;
    uint32_t target = current + HEAP_BLOCK_HEADER + need;
    if (target < current) {
        return NULL;
    }
    uint32_t result = sver_mem_set_size(target);
    if (sver_is_error(result) || !heap_sync()) {
        return NULL;
    }
    block = heap_first;
    while (block != NULL) {
        if (!block->used && block->size >= need) {
            return heap_take(block, need);
        }
        block = block->next;
    }
    return NULL;
}

void *calloc(size_t count, size_t size) {
    if (count != 0u && size > (size_t)-1 / count) {
        return NULL;
    }
    size_t total = count * size;
    void *ptr = malloc(total);
    if (ptr != NULL) {
        memset(ptr, 0, total);
    }
    return ptr;
}

void free(void *ptr) {
    if (ptr == NULL) {
        return;
    }
    heap_block *block = (heap_block *)(uintptr_t)((uint8_t *)ptr - HEAP_BLOCK_HEADER);
    if (!block->used) {
        return;
    }
    block->used = 0u;
    if (block->next != NULL && !block->next->used) {
        heap_block *next = block->next;
        block->size += HEAP_BLOCK_HEADER + next->size;
        block->next = next->next;
        if (next->next != NULL) {
            next->next->prev = block;
        } else {
            heap_last = block;
        }
    }
    if (block->prev != NULL && !block->prev->used) {
        heap_block *prev = block->prev;
        prev->size += HEAP_BLOCK_HEADER + block->size;
        prev->next = block->next;
        if (block->next != NULL) {
            block->next->prev = prev;
        } else {
            heap_last = prev;
        }
    }
}

void *realloc(void *ptr, size_t size) {
    if (ptr == NULL) {
        return malloc(size);
    }
    if (size == 0u) {
        free(ptr);
        return NULL;
    }
    if (size > (size_t)0xfffffff0u) {
        return NULL;
    }
    uint32_t need = heap_align((uint32_t)size);
    if (need < (uint32_t)size) {
        return NULL;
    }
    heap_block *block = (heap_block *)(uintptr_t)((uint8_t *)ptr - HEAP_BLOCK_HEADER);
    if (block->size >= need) {
        heap_split(block, need);
        return ptr;
    }
    if (block->next != NULL && !block->next->used &&
        block->size + HEAP_BLOCK_HEADER + block->next->size >= need) {
        heap_block *next = block->next;
        block->size += HEAP_BLOCK_HEADER + next->size;
        block->next = next->next;
        if (next->next != NULL) {
            next->next->prev = block;
        } else {
            heap_last = block;
        }
        heap_split(block, need);
        return ptr;
    }
    uint32_t old_size = block->size;
    void *fresh = malloc(size);
    if (fresh == NULL) {
        return NULL;
    }
    memcpy(fresh, ptr, old_size);
    free(ptr);
    return fresh;
}
