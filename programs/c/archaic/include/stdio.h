/* Minimal C library stdio for the Archaic core: console output and files
   through the seVer syscalls. Only what the core uses. */
#ifndef SVER_ARCHAIC_STDIO_H
#define SVER_ARCHAIC_STDIO_H

#include <stddef.h>

typedef struct sv_file FILE;

extern FILE *stdin;
extern FILE *stdout;
extern FILE *stderr;

#define EOF (-1)

FILE *fopen(const char *path, const char *mode);
int getc(FILE *file);
int putc(int ch, FILE *file);
size_t fwrite(const void *ptr, size_t size, size_t count, FILE *file);
int fclose(FILE *file);
int fflush(FILE *file);
int printf(const char *format, ...);
int fprintf(FILE *file, const char *format, ...);
int sprintf(char *out, const char *format, ...);

#endif
