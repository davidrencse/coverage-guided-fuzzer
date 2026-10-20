#include <stdlib.h>
#include <stdio.h>
int main(void) {
    int c = getchar();
    volatile char *p = malloc(8);
    if (!p) return 1;
    p[c == 'X' ? 16 : 0] = 1;
    free((void *)p);
    return 0;
}
