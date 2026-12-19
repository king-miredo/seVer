#include "sver.h"

static void print_int(int32_t value) {
    char buffer[12];
    int index = 0;
    uint32_t magnitude;
    if (value < 0) {
        sver_putchar('-');
        magnitude = (uint32_t)(-(value + 1)) + 1u;
    } else {
        magnitude = (uint32_t)value;
    }
    do {
        buffer[index] = (char)('0' + magnitude % 10u);
        index++;
        magnitude /= 10u;
    } while (magnitude != 0);
    while (index > 0) {
        index--;
        sver_putchar(buffer[index]);
    }
}

int main(void) {
    sver_puts("hello from C on seVer\n");
    print_int(6 * 7);
    sver_putchar('\n');
    print_int(-12345);
    sver_putchar('\n');
    return 0;
}
